# Installs a release from a folder on Windows the way a person would, and sees if it works. For
# GitHub's machines: it really installs things. Pictures of the app end up in seen/.
param([string]$Release)
$ErrorActionPreference = 'Stop'
# The reason ends up on the run's own page, which anyone can read without signing in.
trap { Write-Host "::error::$step $_ (line $($_.InvocationInfo.ScriptLineNumber)) $(("$last" -replace '\r?\n', ' | '))"; exit 1 }
Set-Location (Split-Path $PSScriptRoot)
$source = (Resolve-Path $Release).Path
$version = (Select-String -Path "$source\latest.txt" -Pattern '^version=(.*)$').Matches[0].Groups[1].Value
$app = "$env:LOCALAPPDATA\Programs\Orson Code"; $orson = "$app\orson.exe"
function Step($s) { $script:step = "${s}:"; $script:last = ''; Write-Host "`n== $s" }
function Must($what, [bool]$so) { if (-not $so) { throw "Not so: $what" }; Write-Host "ok: $what" }
function Install { $o = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File install.ps1 @args | Out-String; $script:code = $LASTEXITCODE; $script:last = $o; Write-Host $o; $o }
Step 'Only looking'
$null = Install -Check -From $source; Must 'it only looked' ($code -eq 0 -and -not (Test-Path $app))
Step 'Installing'
$null = Install -Yes -From $source; Must 'it installed' ($code -eq 0 -and (& $orson --version) -eq $version)
Must 'the start menu has it' (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Orson Code.lnk")
Step 'Again, with nothing to do'
Must 'it notices' ((Install -Yes -From $source) -match 'already the newest')
Step 'The way the site says, in the same window'
$env:ORSON_FROM = $source
Get-Content -Raw install.ps1 | Invoke-Expression
Must 'this window goes on, as it was' (-not (Get-Command Install-OrsonCode -ErrorAction SilentlyContinue) -and -not (Test-Path Variable:\orsonCode) -and $ErrorActionPreference -eq 'Stop')
Step 'From Git Bash'
# With what goes wrong as well. Without it, this once failed on GitHub and said nothing.
$o = & 'C:\Program Files\Git\bin\bash.exe' -c "./install.sh --check --from '$($source -replace '\\', '/')' 2>&1" | Out-String; $last = "code $LASTEXITCODE, $o"; Write-Host $o
Must 'it hands over' ($o -match 'This PC' -and $o -match 'only a look')
Step 'Over an older version that is open'
Set-Content "$app\VERSION" '0.0.1'
$env:ORSON_DATA = Join-Path $env:TEMP 'orson-try'; $null = New-Item -ItemType Directory -Force $env:ORSON_DATA
$p = Start-Process "$app\orson-code.exe" -PassThru; Start-Sleep 12
Must 'the app stays open' (-not $p.HasExited)
$null = New-Item -ItemType Directory -Force seen
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $i = New-Object Drawing.Bitmap $b.Width, $b.Height
[Drawing.Graphics]::FromImage($i).CopyFromScreen($b.Location, [Drawing.Point]::Empty, $b.Size); $i.Save("$PWD\seen\app.png")
$o = Install -Yes -From $source
Must 'it replaced it anyway, and says so' ($code -eq 0 -and $o -match '0\.0\.1' -and $o -match 'was open' -and (Get-Content "$app\VERSION") -eq $version)
Stop-Process -Id $p.Id -Force
Step 'A wrong download'
$bad = Join-Path $env:TEMP 'orson-bad'; Copy-Item -Recurse $source $bad; Get-ChildItem $bad -Filter *.zip | ForEach-Object { Add-Content -LiteralPath $_.FullName 'x' -NoNewline }
$null = Install -Yes -Force -From $bad; Must 'it refuses' ($code -eq 1 -and (& $orson --version) -eq $version)
