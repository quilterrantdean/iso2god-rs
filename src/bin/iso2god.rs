use std::io::{Seek, SeekFrom, Write};

use std::fs;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::exit;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

use anyhow::{Context, Error};

use iso2god::executable::TitleInfo;
use iso2god::god::ContentType;
use iso2god::{game_list, god, iso};

#[cfg(all(windows, target_arch = "x86"))]
#[path = "../xp.rs"]
mod xp;

struct Cli {
    /// ISO file to convert
    source_iso: PathBuf,
    /// A folder to write resulting GOD files to
    dest_dir: PathBuf,
    /// Do not convert anything, just print the title info
    dry_run: bool,
    /// Set game title
    game_title: Option<String>,
    /// Whether to trim off unused space from the ISO image
    trim: TrimMode,
    /// Number of worker threads to use
    num_threads: usize,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum TrimMode {
    /// (default) Trim unallocated space from the end
    FromEnd,

    /// Trim nothing
    None,
    // TODO
    // FullRebuild,
}

const USAGE: &str = "Usage: iso2god [OPTIONS] <SOURCE_ISO> <DEST_DIR>";

const HELP: &str = "\
A tool to convert between Xbox 360 ISO and Games On Demand file formats

Usage: iso2god [OPTIONS] <SOURCE_ISO> <DEST_DIR>

Arguments:
  <SOURCE_ISO>  ISO file to convert
  <DEST_DIR>    A folder to write resulting GOD files to

Options:
      --dry-run             Do not convert anything, just print the title info
      --game-title <TITLE>  Set game title
      --trim[=<TRIM>]       from-end (default): trim unallocated space from the end
                            none: trim nothing
  -j, --num-threads <N>     Number of worker threads to use [default: 1]
  -h, --help                Print help
  -V, --version             Print version";

fn usage_error(message: &str) -> ! {
    eprintln!("error: {message}\n\n{USAGE}\n\nFor more information, try '--help'.");
    exit(2);
}

fn parse_args() -> Cli {
    let mut args = std::env::args_os().skip(1);
    let mut paths = Vec::<PathBuf>::new();
    let mut dry_run = false;
    let mut game_title = None;
    let mut trim = TrimMode::FromEnd;
    let mut num_threads = 1;
    let mut options = true;

    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy().into_owned();
        if !options || !text.starts_with('-') || text == "-" {
            paths.push(arg.into());
            continue;
        }

        // "--nome=valor", "-jN" e "-j=N"
        let (name, inline) = match text.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None if text.starts_with("-j") && text.len() > 2 => ("-j", Some(&text[2..])),
            None => (text.as_str(), None),
        };
        let mut value = || match inline {
            Some(value) => value.to_owned(),
            None => match args.next() {
                Some(value) => value.to_string_lossy().into_owned(),
                None => usage_error(&format!("a value is required for '{name}'")),
            },
        };

        match (name, inline) {
            ("--", None) => options = false,
            ("--dry-run", None) => dry_run = true,
            ("--game-title", _) => game_title = Some(value()),
            ("--trim", None | Some("from-end")) => trim = TrimMode::FromEnd,
            ("--trim", Some("none")) => trim = TrimMode::None,
            ("-j" | "--num-threads", _) => {
                let value = value();
                num_threads = value
                    .parse()
                    .unwrap_or_else(|_| usage_error(&format!("invalid number '{value}'")));
            }
            ("-h" | "--help", None) => {
                println!("{HELP}");
                exit(0);
            }
            ("-V" | "--version", None) => {
                println!("iso2god {}", env!("CARGO_PKG_VERSION"));
                exit(0);
            }
            _ => usage_error(&format!("unexpected argument '{text}'")),
        }
    }

    let Ok([source_iso, dest_dir]) = <[PathBuf; 2]>::try_from(paths) else {
        usage_error("expected exactly two arguments: <SOURCE_ISO> <DEST_DIR>");
    };

    Cli {
        source_iso,
        dest_dir,
        dry_run,
        game_title,
        trim,
        num_threads,
    }
}

/// Abre a ISO avisando o Windows de que a leitura é sequencial.
fn open_source(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
        options.custom_flags(FILE_FLAG_SEQUENTIAL_SCAN);
    }
    options.open(path)
}

fn main() -> Result<(), Error> {
    let args = parse_args();

    if args.num_threads == 1 {
        eprintln!(
            "The default number of threads was changed to 1 because of the problems witn Windows and/or hard drives."
        );
        eprintln!(
            "If you don't use Windows or use and SSD, might be worth increasing it with the -j <N> flag!"
        );
    }

    println!("extracting ISO metadata");

    let source_iso_file =
        open_source(&args.source_iso).context("error opening source ISO file")?;

    let source_iso_file_meta =
        fs::metadata(&args.source_iso).context("error reading source ISO file metadata")?;

    let mut source_iso =
        iso::IsoReader::read(source_iso_file).context("error reading source ISO")?;

    let title_info =
        TitleInfo::from_image(&mut source_iso).context("error reading image executable")?;

    let exe_info = title_info.execution_info;
    let content_type = title_info.content_type;

    {
        let title_id = format!("{:08X}", exe_info.title_id);
        let name = game_list::find_title_by_id(exe_info.title_id).unwrap_or("(unknown)".to_owned());

        println!("Title ID: {title_id}");
        println!("    Name: {name}");
        match content_type {
            ContentType::GamesOnDemand => println!("    Type: Games on Demand"),
            ContentType::XboxOriginal => println!("    Type: Xbox Original"),
        }
    }

    if args.dry_run {
        return Ok(());
    }

    let data_size = if args.trim == TrimMode::FromEnd {
        source_iso.get_max_used_prefix_size()
    } else {
        let root_offset = source_iso.volume_descriptor.root_offset;
        source_iso_file_meta.len() - root_offset
    };

    let block_count = data_size.div_ceil(god::BLOCK_SIZE);
    let part_count = block_count.div_ceil(god::BLOCKS_PER_PART);

    let file_layout = god::FileLayout::new(&args.dest_dir, &exe_info, content_type);

    println!("clearing data directory");

    ensure_empty_dir(&file_layout.data_dir_path()).context("error clearing data directory")?;

    println!("writing part files:  0/{part_count}");

    let progress = AtomicUsize::new(0);
    let next_part = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let root_offset = source_iso.volume_descriptor.root_offset;

    // cada thread converte uma parte de cada vez, até não haver mais
    let worker = || -> Result<(), Error> {
        while !failed.load(Ordering::Relaxed) {
            let part_index = next_part.fetch_add(1, Ordering::Relaxed) as u64;
            if part_index >= part_count {
                break;
            }

            let result = convert_part(&args.source_iso, root_offset, &file_layout, part_index);
            if result.is_err() {
                failed.store(true, Ordering::Relaxed);
            }
            result?;

            let cur = 1 + progress.fetch_add(1, Ordering::Relaxed);
            println!("writing part files: {cur:2}/{part_count}");
        }
        Ok(())
    };

    let num_threads = match args.num_threads {
        0 => thread::available_parallelism().map_or(1, |n| n.get()),
        n => n,
    };

    thread::scope(|scope| {
        let workers: Vec<_> = (1..num_threads.min(part_count as usize))
            .map(|_| scope.spawn(&worker))
            .collect();
        let mut result = worker();
        for other in workers {
            result = result.and(other.join().expect("worker thread panicked"));
        }
        result
    })?;

    println!("calculating MHT hash chain");

    let mut mht =
        read_part_mht(&file_layout, part_count - 1).context("error reading part file MHT")?;

    for prev_part_index in (0..part_count - 1).rev() {
        let mut prev_mht =
            read_part_mht(&file_layout, prev_part_index).context("error reading part file MHT")?;

        prev_mht.add_hash(&mht.digest());

        write_part_mht(&file_layout, prev_part_index, &prev_mht)
            .context("error writing part file MHT")?;

        mht = prev_mht;
    }

    let last_part_size = fs::metadata(file_layout.part_file_path(part_count - 1))
        .map(|m| m.len())
        .context("error reading part file")?;

    println!("writing con header");

    let mut con_header = god::ConHeaderBuilder::new()
        .with_execution_info(&exe_info)
        .with_block_counts(block_count as u32, 0)
        .with_data_parts_info(
            part_count as u32,
            last_part_size + (part_count - 1) * god::BLOCK_SIZE * 0xa290,
        )
        .with_content_type(content_type)
        .with_mht_hash(&mht.digest());

    let game_title = args
        .game_title
        .or(game_list::find_title_by_id(exe_info.title_id));
    if let Some(game_title) = game_title {
        con_header = con_header.with_game_title(&game_title);
    }

    let con_header = con_header.finalize();

    let mut con_header_file = File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(file_layout.con_header_file_path())
        .context("cannot open con header file")?;

    con_header_file
        .write_all(&con_header)
        .context("error writing con header file")?;

    println!("done");

    Ok(())
}

fn convert_part(
    source_iso: &Path,
    root_offset: u64,
    file_layout: &god::FileLayout,
    part_index: u64,
) -> Result<(), Error> {
    let mut iso_data_volume = open_source(source_iso)?;
    iso_data_volume.seek(SeekFrom::Start(root_offset))?;

    let part_file = File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(file_layout.part_file_path(part_index))
        .context("error creating part file")?;

    god::write_part(iso_data_volume, part_index, part_file).context("error writing part file")
}

// `fs::remove_dir_all` usa funções do Vista: apagam-se só os ficheiros "Data*".
fn ensure_empty_dir(path: &Path) -> Result<(), Error> {
    if fs::exists(path)? {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with("Data") && !entry.file_type()?.is_dir()
            {
                fs::remove_file(entry.path())?;
            }
        }
    };
    fs::create_dir_all(path)?;
    Ok(())
}

fn read_part_mht(file_layout: &god::FileLayout, part_index: u64) -> Result<god::HashList, Error> {
    let part_file = file_layout.part_file_path(part_index);
    let mut part_file = File::options().read(true).open(part_file)?;
    god::HashList::read(&mut part_file)
}

fn write_part_mht(
    file_layout: &god::FileLayout,
    part_index: u64,
    mht: &god::HashList,
) -> Result<(), Error> {
    let part_file = file_layout.part_file_path(part_index);
    let mut part_file = File::options().write(true).open(part_file)?;
    mht.write(&mut part_file)?;
    Ok(())
}
