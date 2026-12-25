# Writes the licenses of everything inside the program: scripts/licenses.ps1 <file>
param([Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
$meta = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
$used = cargo tree --edges normal --prefix none --format '{p}' --locked --target x86_64-pc-windows-msvc | ForEach-Object { ($_ -split ' ')[0..1] -join ' ' } | Sort-Object -Unique
$text = New-Object System.Text.StringBuilder
$n = 0
foreach ($p in $meta.packages | Sort-Object name) {
    if ($p.name -eq 'usual' -or $used -notcontains "$($p.name) v$($p.version)") { continue }
    $n++
    [void]$text.AppendLine("==== $($p.name) $($p.version) ($($p.license)) $($p.repository)")
    Get-ChildItem (Split-Path $p.manifest_path) -Recurse -File | Where-Object { $_.Name -match '^(LICEN[CS]E|COPYING|NOTICE|OFL|UFL)|(OFL|UFL|LICENSE)\.txt$' } | ForEach-Object {
        [void]$text.AppendLine("---- $($_.Name)").AppendLine([IO.File]::ReadAllText($_.FullName))
    }
}
if ($n -lt 10) { throw "only $n packages found" }
[IO.File]::WriteAllText([IO.Path]::GetFullPath([IO.Path]::Combine($PWD.Path, $Out)), $text.ToString())
"$n packages"
