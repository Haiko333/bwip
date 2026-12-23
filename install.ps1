# Installe bwip sur Windows depuis les releases GitHub.
#   irm https://raw.githubusercontent.com/Haiko333/bwip/main/install.ps1 | iex
# Variables : BWIP_VERSION (ex. v0.1.1, sinon la dernière), BWIP_INSTALL_DIR (sinon %LOCALAPPDATA%\Programs\bwip).
# Tout tient dans un bloc : avec `iex`, les réglages ne fuient pas dans la session de l'utilisateur.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # la barre de progression ralentit beaucoup Windows PowerShell 5.1
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $repo = 'Haiko333/bwip'
    $target = 'x86_64-pc-windows-msvc' # tourne aussi sur Windows ARM, en émulation x64
    $dir = if ($env:BWIP_INSTALL_DIR) { $env:BWIP_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\bwip' }

    $version = $env:BWIP_VERSION
    if (-not $version) {
        $version = (Invoke-RestMethod -UseBasicParsing "https://api.github.com/repos/$repo/releases/latest").tag_name
    }
    if ($version -notmatch '^v') { throw "bwip : version introuvable ($version)." }

    $name = "bwip-$version-$target"
    $base = "https://github.com/$repo/releases/download/$version"
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("bwip-" + [guid]::NewGuid())
    New-Item -ItemType Directory $tmp | Out-Null
    try {
        Write-Host "bwip $version ($target)"
        $zip = Join-Path $tmp "$name.zip"
        Invoke-WebRequest -UseBasicParsing "$base/$name.zip" -OutFile $zip
        Invoke-WebRequest -UseBasicParsing "$base/$name.zip.sha256" -OutFile "$zip.sha256"
        $expected = ((Get-Content -Raw "$zip.sha256").Trim() -split '\s+')[0]
        $actual = (Get-FileHash $zip -Algorithm SHA256).Hash
        if ($actual -ne $expected) { throw 'bwip : empreinte SHA-256 incorrecte, archive rejetée.' }

        Expand-Archive $zip -DestinationPath $tmp
        New-Item -ItemType Directory -Force $dir | Out-Null
        try {
            Copy-Item (Join-Path $tmp "$name\bwip.exe") (Join-Path $dir 'bwip.exe') -Force
        } catch {
            throw "bwip : impossible de remplacer $dir\bwip.exe. Ferme bwip s'il tourne, puis relance."
        }
        Write-Host "installé : $dir\bwip.exe"
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -notcontains $dir) {
        [Environment]::SetEnvironmentVariable('Path', ((@($userPath, $dir) | Where-Object { $_ }) -join ';'), 'User')
        $env:Path = "$env:Path;$dir"
        Write-Host "$dir ajouté au PATH de l'utilisateur (ouvre un nouveau terminal ailleurs)."
    }
    Write-Host 'lance : bwip (dans Windows Terminal)'
}
