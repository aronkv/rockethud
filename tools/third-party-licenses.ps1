# Collects the license texts of all Rust crates used by RocketPing into
# THIRD-PARTY-LICENSES.txt. The exe contains their code, and most of these licenses ask
# for their text to be shipped with it. Run from the project folder: pwsh tools/third-party-licenses.ps1
$ErrorActionPreference = 'Stop'

$json = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
$crates = ($json | ConvertFrom-Json).packages | Where-Object { $_.source } | Sort-Object name, version

$out = [System.Text.StringBuilder]::new()
[void]$out.AppendLine("RocketPing uses the following Rust crates.`nThe license texts follow below the list.`n")
$texts = [ordered]@{}   # license text -> crates that ship it
foreach ($c in $crates) {
    $id = "$($c.name) $($c.version)"
    $license = if ($c.license) { $c.license } else { 'see license text' }
    [void]$out.AppendLine("- $id ($license) $($c.repository)")
    $files = Get-ChildItem (Split-Path $c.manifest_path) -File | Where-Object { $_.Name -match '^(LICEN[SC]E|COPYING|NOTICE|UNLICENSE)' }
    if (-not $files) { [void]$out.AppendLine('    (the crate ships no license file)') }
    foreach ($f in $files) {
        $text = [IO.File]::ReadAllText($f.FullName).Replace("`r`n", "`n").Trim()
        if (-not $texts.Contains($text)) { $texts[$text] = [System.Collections.Generic.List[string]]::new() }
        if (-not $texts[$text].Contains($id)) { $texts[$text].Add($id) }
    }
}
[void]$out.AppendLine("- Rust standard library (MIT OR Apache-2.0) https://github.com/rust-lang/rust")
foreach ($e in $texts.GetEnumerator()) {
    [void]$out.AppendLine("`n$('=' * 80)`nUsed by: $($e.Value -join ', ')`n$('=' * 80)`n`n$($e.Key)")
}
[IO.File]::WriteAllText((Join-Path $PWD 'THIRD-PARTY-LICENSES.txt'), $out.ToString().Replace("`r`n", "`n"))
Write-Host "$($crates.Count) crates, $($texts.Count) different license texts"
