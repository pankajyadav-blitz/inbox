# Install inbox from the latest GitHub release (PowerShell).
#   irm https://raw.githubusercontent.com/pankajyadav-blitz/inbox/main/install.ps1 | iex
$ErrorActionPreference = "Stop"
$repo = "pankajyadav-blitz/inbox"
$asset = "inbox-windows-x86_64.exe"
$dir = if ($env:INBOX_INSTALL_DIR) { $env:INBOX_INSTALL_DIR } else { "$env:LOCALAPPDATA\Programs\inbox" }
New-Item -ItemType Directory -Force $dir | Out-Null
$url = "https://github.com/$repo/releases/latest/download/$asset"
Write-Host "Downloading $url"
Invoke-WebRequest -Uri $url -OutFile "$dir\inbox.exe"
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (($userPath -split ';') -notcontains $dir) {
    [Environment]::SetEnvironmentVariable("Path", "$userPath;$dir", "User")
    Write-Host "Added $dir to your user PATH. Open a new terminal."
}
Write-Host "Installed $dir\inbox.exe"
& "$dir\inbox.exe" --version