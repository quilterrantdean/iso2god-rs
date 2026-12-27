#!/bin/sh
# Falha se o executável puder deixar de arrancar no Windows XP.
# Uso: sh xp/check-imports.sh iso2god.exe
set -eu
dir=$(dirname "$0")
pe=$(${OBJDUMP:-i686-w64-mingw32-objdump} -p "$1")

for field in 'MajorSubsystemVersion[[:space:]]+5' 'MinorSubsystemVersion[[:space:]]+1'; do
    echo "$pe" | grep -qE "^$field\$" || { echo "Subsistema diferente de 5.1"; exit 1; }
done

imports=$(echo "$pe" | awk '
    /DLL Name:/ { dll = tolower($3); next }
    /^[A-Z]/    { dll = "" }
    dll && /^\t[0-9a-f]+\t/ && !/Member-Name/ && NF >= 2 { print dll, $NF }')
[ "$(echo "$imports" | wc -l)" -ge 40 ] || { echo "Não consegui ler as importações"; exit 1; }

# imports-allowed.txt só tem funções que existem no XP.
unknown=$(echo "$imports" | grep -vxF -f "$dir/imports-allowed.txt" || true)
if [ -n "$unknown" ]; then
    echo "Importações novas. Confirmar que existem no XP antes de as acrescentar"
    echo "a xp/imports-allowed.txt; se não existirem, substituí-las em src/xp.rs:"
    echo "$unknown"
    exit 1
fi
echo "OK: $(echo "$imports" | wc -l) importações, todas existentes no XP"
