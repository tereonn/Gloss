# Installs gloss on Windows from the latest GitHub release, in PowerShell:
#
#   irm https://raw.githubusercontent.com/tereonn/Gloss/main/install.ps1 | iex
#
# Puts gloss.exe in %LOCALAPPDATA%\Programs\gloss and adds that directory to the user's PATH;
# no administrator rights are needed. Settings, all optional:
#   $env:GLOSS_VERSION      the release to install, e.g. v0.1.0; the latest when not set
#   $env:GLOSS_INSTALL_DIR  where to put gloss.exe; %LOCALAPPDATA%\Programs\gloss when not set
#
# The script is run with `iex`, in the user's own session: it never calls `exit`, which would
# close their window, and stops with an error instead.

function Install-Gloss {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    # Windows PowerShell 5 does not offer TLS 1.2 by default, and GitHub requires it.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $repo = 'tereonn/Gloss'
    $target = 'x86_64-pc-windows-msvc'

    $arch = $env:PROCESSOR_ARCHITECTURE
    if ($arch -eq 'ARM64') {
        Write-Host 'Windows on ARM: installing the x86_64 build, which runs under emulation.'
    } elseif ($arch -ne 'AMD64') {
        throw "gloss install: there is no ready build for $arch. Build it with Rust instead:`n  cargo install --locked --git https://github.com/$repo gloss"
    }

    $version = $env:GLOSS_VERSION
    if (-not $version) {
        $release = Invoke-RestMethod -UseBasicParsing "https://api.github.com/repos/$repo/releases/latest"
        $version = $release.tag_name
    }
    $dir = $env:GLOSS_INSTALL_DIR
    if (-not $dir) {
        $dir = Join-Path $env:LOCALAPPDATA 'Programs\gloss'
    }

    $archive = "gloss-$version-$target.zip"
    $url = "https://github.com/$repo/releases/download/$version/$archive"
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("gloss-" + [Guid]::NewGuid())
    New-Item -ItemType Directory -Path $tmp | Out-Null

    try {
        Write-Host "Downloading gloss $version for $target"
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile (Join-Path $tmp $archive)
        Invoke-WebRequest -UseBasicParsing -Uri "$url.sha256" -OutFile (Join-Path $tmp "$archive.sha256")

        $expected = ((Get-Content (Join-Path $tmp "$archive.sha256") -Raw).Trim() -split '\s+')[0]
        $actual = (Get-FileHash -Algorithm SHA256 (Join-Path $tmp $archive)).Hash
        if ($actual -ne $expected) {
            throw 'gloss install: the download is damaged: its SHA-256 does not match'
        }

        Expand-Archive -Path (Join-Path $tmp $archive) -DestinationPath $tmp -Force
        New-Item -ItemType Directory -Path $dir -Force | Out-Null
        try {
            Copy-Item (Join-Path $tmp 'gloss.exe') (Join-Path $dir 'gloss.exe') -Force
        } catch {
            throw "gloss install: cannot replace $dir\gloss.exe; close every running gloss and try again"
        }
        Write-Host "Installed $dir\gloss.exe"
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }

    # The user's PATH is read and written in the registry as it is, so that its entries such as
    # %USERPROFILE%\bin stay unexpanded.
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    try {
        $userPath = $key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $parts = @($userPath -split ';' | Where-Object { $_ })
        $known = $parts | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\') }
        if ($known -notcontains $dir.TrimEnd('\')) {
            $key.SetValue('Path', (($parts + $dir) -join ';'), [Microsoft.Win32.RegistryValueKind]::ExpandString)
            # Setting a variable this way tells running programs, Explorer among them, that the
            # environment changed, so that a new terminal gets the new PATH.
            [Environment]::SetEnvironmentVariable('GLOSS_INSTALLER', '1', 'User')
            [Environment]::SetEnvironmentVariable('GLOSS_INSTALLER', $null, 'User')
            Write-Host "Added $dir to your PATH; open a new terminal to use gloss."
        }
    } finally {
        $key.Close()
    }
    if (($env:Path -split ';') -notcontains $dir) {
        $env:Path = "$env:Path;$dir"
    }
}

Install-Gloss
