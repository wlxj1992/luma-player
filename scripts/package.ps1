#Requires -Version 7.0
[CmdletBinding()]
param([switch]$PackageOnly)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$version = (Select-String -LiteralPath (Join-Path $root 'Cargo.toml') -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+)"$').Matches[0].Groups[1].Value
$base = "Luma-$version-windows-x64"
$dist = Join-Path $root 'dist'
$stage = Join-Path $dist ("stage-" + [guid]::NewGuid().ToString("N"))
$app = Join-Path $stage 'Luma'
$notices = Join-Path $app 'Notices'
$archive = Join-Path $dist "$base.zip"
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $root
try {
    if (-not $PackageOnly) {
        $toolchain = (rustc -vV) -join " "
        if ($toolchain -notmatch 'host: x86_64-pc-windows-msvc') { throw "Use Rust for x86_64-pc-windows-msvc." }
        $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
        $flags = @("--remap-path-prefix=$root=.", "--remap-path-prefix=$cargoHome=cargo")
        if ($previousFlags) { $flags += $previousFlags }
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
        foreach ($sub in '.', 'setup', 'stream') {
            $target = Join-Path $root "$sub/target"
            cargo build --locked --release --manifest-path "$sub/Cargo.toml" --target-dir $target
            if ($LASTEXITCODE -ne 0) { throw "Build failed in $sub" }
        }
    }
    New-Item -ItemType Directory -Path $notices -Force | Out-Null
    Copy-Item -LiteralPath 'target/release/Luma.exe', 'setup/target/release/luma-setup.exe', 'stream/target/release/luma-stream.exe', 'LICENSE', 'QuickStart.txt' -Destination $app
    Copy-Item -LiteralPath 'THIRD_PARTY.txt' -Destination (Join-Path $notices 'player.txt')
    Copy-Item -LiteralPath 'setup/THIRD_PARTY.txt' -Destination (Join-Path $notices 'setup.txt')
    Copy-Item -LiteralPath 'stream/THIRD_PARTY.txt' -Destination (Join-Path $notices 'stream.txt')
    Copy-Item -LiteralPath 'icons/LICENSE' -Destination (Join-Path $notices 'Lucide.txt')
    Copy-Item -LiteralPath 'setup/README.md' -Destination (Join-Path $notices 'engine.md')
    $tmpZip = "$stage.zip"
    [IO.Compression.ZipFile]::CreateFromDirectory($stage, $tmpZip, [IO.Compression.CompressionLevel]::Optimal, $false)
    [IO.File]::Move($tmpZip, $archive, $true)
    $sha = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    "$sha  $base.zip" | Set-Content -LiteralPath (Join-Path $dist 'SHA256SUMS.txt') -Encoding utf8NoBOM
    Write-Output "$archive  $sha"
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    Pop-Location
    if ([IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($stage)) -eq [IO.Path]::GetFullPath($dist) -and
        (Split-Path -Leaf $stage) -match '^stage-[a-f0-9]{32}$' -and (Test-Path -LiteralPath $stage)) {
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
}
