# Installs the Magentos command line client from a Magentos downloader.
#
#   irm __MAGENTOS_DOWNLOAD_URL__/install.ps1 | iex
#   $env:MAGENTOS_FLAVOR = "tui"; irm __MAGENTOS_DOWNLOAD_URL__/install.ps1 | iex
#
# MAGENTOS_FLAVOR=tui installs the build with the terminal console
# (`magentos tui`) and the agent runner (`magentos run`). MAGENTOS_DOWNLOAD_URL
# and MAGENTOS_INSTALL_DIR override the server and the directory (default
# %LOCALAPPDATA%\Programs\magentos, added to the user PATH).

function Install-Magentos {
    $ErrorActionPreference = "Stop"
    $ProgressPreference = "SilentlyContinue"

    $base = if ($env:MAGENTOS_DOWNLOAD_URL) { $env:MAGENTOS_DOWNLOAD_URL } else { "__MAGENTOS_DOWNLOAD_URL__" }
    $dir = if ($env:MAGENTOS_INSTALL_DIR) { $env:MAGENTOS_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "Programs\magentos" }
    $flavor = if ($env:MAGENTOS_FLAVOR) { $env:MAGENTOS_FLAVOR } else { "cli" }
    if ($flavor -notin @("cli", "tui")) {
        throw "MAGENTOS_FLAVOR must be cli or tui, not $flavor"
    }

    # Windows on ARM runs the x86_64 build under emulation.
    $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    if ($arch -notin @("AMD64", "ARM64")) {
        throw "no build for $arch Windows"
    }

    $url = "$base/downloads/$flavor/windows-x86_64/magentos.exe"
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("magentos-" + [Guid]::NewGuid())
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        Write-Host "Downloading $url"
        $exe = Join-Path $tmp "magentos.exe"
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $exe
        $sum = Join-Path $tmp "magentos.exe.sha256"
        Invoke-WebRequest -UseBasicParsing -Uri "$url.sha256" -OutFile $sum

        $expected = ((Get-Content -Raw $sum).Trim() -split "\s+")[0].ToLowerInvariant()
        $actual = (Get-FileHash -Algorithm SHA256 $exe).Hash.ToLowerInvariant()
        if ($expected -ne $actual) {
            throw "checksum mismatch for $url (expected $expected, got $actual)"
        }

        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        Move-Item -Force $exe (Join-Path $dir "magentos.exe")
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }

    $version = try { (Invoke-RestMethod -UseBasicParsing -Uri "$base/version").Trim() + " " } catch { "" }
    Write-Host "Installed magentos $version($flavor) to $(Join-Path $dir 'magentos.exe')"

    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $entries = if ($userPath) { $userPath -split ";" } else { @() }
    if ($entries -notcontains $dir) {
        [Environment]::SetEnvironmentVariable("Path", (($entries + $dir) -join ";"), "User")
        $env:Path = "$env:Path;$dir"
        Write-Host "Added $dir to your user PATH; open a new terminal to run ``magentos``."
    }
}

Install-Magentos
