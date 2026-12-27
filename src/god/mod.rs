use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::mpsc;
use std::thread;

use anyhow::Error;

mod con_header;
pub use con_header::*;

mod file_layout;
pub use file_layout::*;

mod gdf_sector;
pub use gdf_sector::*;

mod hash_list;
pub use hash_list::*;

pub const BLOCKS_PER_PART: u64 = 0xa1c4;
pub const BLOCKS_PER_SUBPART: u64 = 0xcc;
pub const BLOCK_SIZE: u64 = 0x1000;
pub const SUBPARTS_PER_PART: u32 = 0xcb;
pub const SUBPART_SIZE: u64 = BLOCK_SIZE * BLOCKS_PER_SUBPART;

/// Buffers em circulação entre a thread que lê e a que calcula e escreve.
const BUFFER_COUNT: usize = 3;

pub fn write_part<R: Read + Seek + Send, W: Write + Seek>(
    mut data_volume: R,
    part_index: u64,
    mut part_file: W,
) -> Result<(), Error> {
    data_volume.seek_relative((part_index * BLOCKS_PER_PART * BLOCK_SIZE) as i64)?;

    let mut master_hash_list = HashList::new();

    let master_hash_list_position = part_file.stream_position()?;
    master_hash_list.write(&mut part_file)?;

    thread::scope(|scope| -> Result<(), Error> {
        // Os canais ficam dentro do scope: se a escrita falhar, fecham-se
        // e a thread de leitura termina em vez de ficar à espera.
        let (full_tx, full_rx) = mpsc::sync_channel::<std::io::Result<Vec<u8>>>(BUFFER_COUNT);
        let (free_tx, free_rx) = mpsc::sync_channel::<Vec<u8>>(BUFFER_COUNT);

        for _ in 0..BUFFER_COUNT {
            free_tx.send(Vec::with_capacity(SUBPART_SIZE as usize))?;
        }

        scope.spawn(move || {
            for _subpart_index in 0..SUBPARTS_PER_PART {
                let Ok(mut buf) = free_rx.recv() else {
                    break;
                };
                buf.clear();

                let read = data_volume
                    .by_ref()
                    .take(SUBPART_SIZE)
                    .read_to_end(&mut buf);
                let is_last = !matches!(read, Ok(n) if n == SUBPART_SIZE as usize);

                if full_tx.send(read.map(|_| buf)).is_err() || is_last {
                    break;
                }
            }
        });

        for subpart_buf in full_rx {
            let subpart_buf = subpart_buf?;

            if subpart_buf.is_empty() {
                break;
            }

            let mut sub_hash_list = HashList::new();

            for block in subpart_buf.chunks(BLOCK_SIZE as usize) {
                sub_hash_list.add_block_hash(block);
            }

            sub_hash_list.write(&mut part_file)?;
            master_hash_list.add_block_hash(sub_hash_list.bytes());

            // escreve o que já está em memória, sem voltar a ler a ISO
            part_file.write_all(&subpart_buf)?;

            // a thread de leitura pode já ter terminado
            let _ = free_tx.send(subpart_buf);
        }

        Ok(())
    })?;

    part_file.seek(SeekFrom::Start(master_hash_list_position))?;
    master_hash_list.write(&mut part_file)?;

    Ok(())
}
