# iso2god-rs para Windows XP

O código é o do [iso2god-rs](https://github.com/iliazeus/iso2god-rs) 1.8.0, em Rust,
com as alterações necessárias para correr no Windows XP de 32 bits (Pentium 4 Prescott).

## Obter o executável

1. Colocar estes ficheiros num repositório no GitHub, incluindo as pastas `.github` e `.cargo`.
2. O workflow **iso2god (Windows XP)** corre a cada *push* (ou em *Actions → Run workflow*).
3. Descarregar o artifact **iso2god-winxp** na página da *run*. Não são criadas releases.

A utilização e as opções são as do original (`iso2god --help`).

## O que mudou

| Ficheiro | Alteração | Motivo |
|---|---|---|
| `src/xp.rs` (novo) | fornece as funções do Windows que o XP não tem | a `std` do Rust importa-as |
| `src/bin/iso2god.rs` | limpeza da pasta `.data` reescrita | `remove_dir_all` usa funções do Vista |
| `src/bin/iso2god.rs` | leitura de argumentos sem `clap`; `-j` com `std::thread` em vez de `rayon` | menos cerca de 320 KB |
| `src/god/mod.rs` | `write_part` lê numa *thread* e calcula/escreve noutra, sem reler a ISO | eficiência |
| `src/iso/directory_table.rs` | um ficheiro vazio já não interrompe a leitura do sector | defeito do original |
| `src/god/con_header.rs` | título limitado a 63 caracteres | defeito do original |
| `Cargo.toml`, `.cargo/config.toml` | perfil de compilação e alvo | tamanho e CPU |
| `.github/workflows/release.yml` | removido | publicava releases |

Na pasta `.data` de destino só são apagados os ficheiros `Data*`, e não a pasta inteira.

## Como funciona a compilação

A `std` é recompilada (`-Z build-std`) para o alvo `i686-win7-windows-gnu`, e o que o
Windows 7 tem mas o XP não é substituído por `src/xp.rs`. O passo
`xp/check-imports.sh` falha se aparecer uma função que não esteja na lista das que
existem no XP, por exemplo depois de actualizar o Rust ou uma dependência.

Para outro CPU, mudar `target-cpu` em `.cargo/config.toml` (`pentium3`, `i686`, ...).

O teste `python xp/smoke.py iso2god.exe` (Python 3.4 ou posterior, também no XP)
compara a saída com a do original.
