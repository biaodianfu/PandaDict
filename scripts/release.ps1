[CmdletBinding()]
param(
    [switch]$SkipQuality
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    function Invoke-Checked {
        param([string]$Name, [scriptblock]$Body)
        Write-Host "==> $Name" -ForegroundColor Cyan
        & $Body
        if ($LASTEXITCODE -ne 0) {
            throw "$Name failed with exit code $LASTEXITCODE"
        }
    }

    if (-not $SkipQuality) {
        Invoke-Checked 'cargo fmt --check' { cargo fmt --all -- --check }
        Invoke-Checked 'cargo clippy' {
            cargo clippy --workspace --all-targets --features mdict -- -D warnings
        }
        Invoke-Checked 'frontend tests' { npm test --prefix crates/pandadict-app }
        Invoke-Checked 'cargo test (targets)' {
            cargo test --workspace --all-targets --features mdict --quiet
        }
        Invoke-Checked 'cargo test (doc)' {
            cargo test --workspace --doc --features mdict --quiet
        }
        Invoke-Checked 'cargo doc' {
            cargo doc --workspace --no-deps --features mdict --quiet
        }
    }

    Invoke-Checked 'build desktop app' {
        cargo build --release --locked -p pandadict-app --bin pandadict-app
    }
    Invoke-Checked 'build CLI' {
        cargo build --release --locked --bin pandadict
    }
    Invoke-Checked 'build examples' {
        cargo build --release --locked --features mdict --examples
    }

    $artifacts = @(
        @('target/release/pandadict-app.exe', 'dist/pandadict-app.exe'),
        @('target/release/pandadict.exe', 'dist/pandadict.exe'),
        @('target/release/examples/basic_usage.exe', 'dist/examples/basic_usage.exe'),
        @('target/release/examples/word_frequency.exe', 'dist/examples/word_frequency.exe'),
        @('target/release/examples/custom_key_and_generics.exe', 'dist/examples/custom_key_and_generics.exe'),
        @('target/release/examples/mdict_query.exe', 'dist/examples/mdict_query.exe')
    )
    foreach ($pair in $artifacts) {
        if (-not (Test-Path -LiteralPath $pair[0] -PathType Leaf)) {
            throw "Missing build output: $($pair[0])"
        }
        Copy-Item -LiteralPath $pair[0] -Destination $pair[1] -Force
    }

    # The installer embeds the files currently in dist/, so it must be built last.
    Invoke-Checked 'build installer' {
        cargo build --release --locked -p pandadict-setup --bin pandadict-setup
    }
    Copy-Item -LiteralPath 'target/release/pandadict-setup.exe' -Destination 'dist/pandadict-setup.exe' -Force

    $checks = @(
        @('target/release/pandadict-app.exe', 'dist/pandadict-app.exe'),
        @('target/release/pandadict.exe', 'dist/pandadict.exe'),
        @('target/release/examples/basic_usage.exe', 'dist/examples/basic_usage.exe'),
        @('target/release/examples/word_frequency.exe', 'dist/examples/word_frequency.exe'),
        @('target/release/examples/custom_key_and_generics.exe', 'dist/examples/custom_key_and_generics.exe'),
        @('target/release/examples/mdict_query.exe', 'dist/examples/mdict_query.exe'),
        @('target/release/pandadict-setup.exe', 'dist/pandadict-setup.exe')
    )
    foreach ($pair in $checks) {
        $sourceHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $pair[0]).Hash
        $distHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $pair[1]).Hash
        if ($sourceHash -ne $distHash) {
            throw "Artifact mismatch: $($pair[1])"
        }
    }

    Write-Host 'Release artifacts rebuilt and verified.' -ForegroundColor Green
    Get-ChildItem dist -Recurse -File -Filter *.exe |
        ForEach-Object { '{0}  {1}' -f $_.FullName.Substring($root.Length + 1), $_.Length }
}
finally {
    Pop-Location
}
