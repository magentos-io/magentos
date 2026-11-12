<#
.SYNOPSIS
  Lance l'API Magentos en local, avec la console web, le worker et l'OAuth GitHub.

.DESCRIPTION
  L'API ne lit pas le fichier .env : ce script le charge dans la session, complÃ¨te
  ce qui manque avec les valeurs de dÃ©veloppement, dÃ©marre PostgreSQL (Docker),
  construit la console web si besoin, puis lance `cargo run`.

  Une variable dÃ©jÃ  dÃ©finie dans votre session l'emporte sur le .env, et le .env
  l'emporte sur les valeurs par dÃ©faut du script. Aucun secret n'est affichÃ©.

.PARAMETER NoWorker
  N'embarque pas le worker (qui intÃ¨gre les changements proposÃ©s par les agents).

.PARAMETER BuildWeb
  Reconstruit la console web mÃªme si web/dist existe.

.PARAMETER SkipDocker
  Ne touche pas Ã  Docker : PostgreSQL tourne dÃ©jÃ  et DATABASE_URL pointe dessus.

.PARAMETER AllowPrivateHosts
  Autorise les hÃ´tes privÃ©s pour les connexions Git (faux GitHub local, scripts/fake_github.py).

.PARAMETER DryRun
  PrÃ©pare et vÃ©rifie tout, affiche le rÃ©sumÃ©, mais ne lance pas l'API.

.EXAMPLE
  .\scripts\dev-api.ps1
  .\scripts\dev-api.ps1 -BuildWeb
  .\scripts\dev-api.ps1 -DryRun -SkipDocker
#>
[CmdletBinding()]
param(
  [switch]$NoWorker,
  [switch]$BuildWeb,
  [switch]$SkipDocker,
  [switch]$AllowPrivateHosts,
  [switch]$DryRun
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Step($text) { Write-Host "==> $text" -ForegroundColor Cyan }
function Fail($text) { Write-Host "ERREUR: $text" -ForegroundColor Red; exit 1 }
function Warn($text) { Write-Host "ATTENTION: $text" -ForegroundColor Yellow }

# DÃ©finit une variable d'environnement sauf si elle a dÃ©jÃ  une valeur.
function Set-Default($name, $value) {
  if ([string]::IsNullOrEmpty([Environment]::GetEnvironmentVariable($name, 'Process'))) {
    [Environment]::SetEnvironmentVariable($name, $value, 'Process')
  }
}
function Get-Var($name) { [Environment]::GetEnvironmentVariable($name, 'Process') }

# --- 1. Le fichier .env ------------------------------------------------------
Step 'Chargement de .env'
$envFile = Join-Path $root '.env'
if (-not (Test-Path $envFile)) {
  Fail ".env introuvable. Copiez .env.example vers .env et remplissez MAGENTOS_SECRET_KEY et MAGENTOS_OPERATOR_TOKEN."
}
$loaded = 0
foreach ($line in Get-Content -LiteralPath $envFile) {
  $text = $line.Trim()
  if ($text -eq '' -or $text.StartsWith('#')) { continue }
  if ($text.StartsWith('export ')) { $text = $text.Substring(7).TrimStart() }
  $cut = $text.IndexOf('=')
  if ($cut -lt 1) { continue }
  $name = $text.Substring(0, $cut).Trim()
  $value = $text.Substring($cut + 1).Trim()
  if ($value.Length -ge 2 -and (($value[0] -eq '"' -and $value[-1] -eq '"') -or ($value[0] -eq "'" -and $value[-1] -eq "'"))) {
    $value = $value.Substring(1, $value.Length - 2)
  }
  # Une valeur vide, comme Compose, veut dire Â« non dÃ©finie Â».
  if ($value -ne '') { Set-Default $name $value; $loaded++ }
}
Write-Host "    $loaded variable(s) lue(s)"

# --- 2. Valeurs par dÃ©faut de dÃ©veloppement ----------------------------------
Set-Default 'DATABASE_URL' 'postgres://magentos:magentos@127.0.0.1:5432/magentos'
Set-Default 'MAGENTOS_BIND_ADDRESS' '127.0.0.1:8080'
Set-Default 'MAGENTOS_SECRET_KEY_VERSION' 'v1'
Set-Default 'RUST_LOG' 'magentos_api=debug,magentos_worker=info,tower_http=info'
if (-not $NoWorker) { Set-Default 'MAGENTOS_EMBEDDED_WORKER' 'true' }
if ($AllowPrivateHosts) { [Environment]::SetEnvironmentVariable('MAGENTOS_TRACKER_ALLOW_PRIVATE_HOSTS', '1', 'Process') }

$bind = Get-Var 'MAGENTOS_BIND_ADDRESS'
$origin = "http://$bind"

# OAuth GitHub : l'app est la mÃªme pour la CLI et le web (GitHub accepte
# plusieurs URI de rappel), seules les URI de rappel diffÃ¨rent.
Set-Default 'MAGENTOS_OAUTH_GITHUB_AUTHORIZATION_URL' 'https://github.com/login/oauth/authorize'
Set-Default 'MAGENTOS_OAUTH_GITHUB_TOKEN_URL' 'https://github.com/login/oauth/access_token'
Set-Default 'MAGENTOS_OAUTH_GITHUB_SCOPES' 'repo'
Set-Default 'MAGENTOS_OAUTH_GITHUB_REDIRECT_URI' 'http://127.0.0.1:50209/callback'
Set-Default 'MAGENTOS_OAUTH_GITHUB_WEB_REDIRECT_URI' "$origin/oauth/callback"
# Un seul jeu d'identifiants suffit : celui qui est défini sert aux deux clients.
foreach ($suffix in 'CLIENT_ID', 'CLIENT_SECRET') {
  $cli = Get-Var "MAGENTOS_OAUTH_GITHUB_$suffix"
  $web = Get-Var "MAGENTOS_OAUTH_GITHUB_WEB_$suffix"
  if ($cli -and -not $web) { Set-Default "MAGENTOS_OAUTH_GITHUB_WEB_$suffix" $cli }
  if ($web -and -not $cli) { Set-Default "MAGENTOS_OAUTH_GITHUB_$suffix" $web }
}
$githubId = Get-Var 'MAGENTOS_OAUTH_GITHUB_CLIENT_ID'
$githubSecret = Get-Var 'MAGENTOS_OAUTH_GITHUB_CLIENT_SECRET'

# --- 3. VÃ©rifications --------------------------------------------------------
Step 'VÃ©rification de la configuration'
$key = Get-Var 'MAGENTOS_SECRET_KEY'
if (-not $key -or $key.StartsWith('replace-with')) {
  Fail "MAGENTOS_SECRET_KEY n'est pas dÃ©fini dans .env. GÃ©nÃ©rez-la UNE fois (la changer rend les identifiants stockÃ©s illisibles) :`n    [Convert]::ToBase64String((1..32 | ForEach-Object { Get-Random -Maximum 256 }) -as [byte[]])"
}
try { $keyBytes = [Convert]::FromBase64String($key) } catch { $keyBytes = $null }
if (-not $keyBytes -or $keyBytes.Length -ne 32) {
  Fail 'MAGENTOS_SECRET_KEY doit Ãªtre du base64 de 32 octets.'
}
$token = Get-Var 'MAGENTOS_OPERATOR_TOKEN'
if (-not $token -or $token.StartsWith('replace-with') -or $token.Length -lt 32) {
  Fail "MAGENTOS_OPERATOR_TOKEN doit faire au moins 32 caractÃ¨res (c'est le jeton que vous saisissez dans la console)."
}

$port = [int]($bind.Split(':')[-1])
$listener = Get-NetTCPConnection -LocalPort $port -State Listen -ErrorAction SilentlyContinue | Select-Object -First 1
if ($listener) {
  $owner = Get-Process -Id $listener.OwningProcess -ErrorAction SilentlyContinue
  $who = if ($owner) { "$($owner.ProcessName) (PID $($owner.Id))" } else { "PID $($listener.OwningProcess)" }
  Fail "Le port $port est dÃ©jÃ  utilisÃ© par $who. ArrÃªtez-le (dÃ©jÃ  une API lancÃ©e ?) ou changez MAGENTOS_BIND_ADDRESS."
}

# --- 4. PostgreSQL -----------------------------------------------------------
if ($SkipDocker) {
  Step 'Docker ignorÃ© (-SkipDocker)'
} else {
  Step 'PostgreSQL (Docker)'
  if (-not (Get-Command docker -ErrorAction SilentlyContinue)) { Fail "docker est introuvable. Installez Docker Desktop, ou utilisez -SkipDocker." }
  docker info *> $null
  if ($LASTEXITCODE -ne 0) {
    $desktop = 'C:\Program Files\Docker\Docker\Docker Desktop.exe'
    if (Test-Path $desktop) {
      Write-Host '    Docker ne rÃ©pond pas : dÃ©marrage de Docker Desktop (jusquâ€™Ã  2 minutes)â€¦'
      Start-Process $desktop
      $deadline = (Get-Date).AddSeconds(120)
      do { Start-Sleep -Seconds 3; docker info *> $null } until ($LASTEXITCODE -eq 0 -or (Get-Date) -gt $deadline)
    }
    docker info *> $null
    if ($LASTEXITCODE -ne 0) { Fail 'Docker ne rÃ©pond pas. Lancez Docker Desktop puis relancez le script.' }
  }
  docker compose up -d --wait postgres
  if ($LASTEXITCODE -ne 0) { Fail "docker compose n'a pas pu dÃ©marrer postgres." }
}

# --- 5. Console web ----------------------------------------------------------
$dist = Join-Path $root 'web\dist\index.html'
if ($BuildWeb -or -not (Test-Path $dist)) {
  Step 'Construction de la console web'
  if (-not (Get-Command npm -ErrorAction SilentlyContinue)) { Fail 'npm est introuvable (Node 22.12 ou plus est requis).' }
  Push-Location (Join-Path $root 'web')
  try {
    if (-not (Test-Path 'node_modules')) { npm ci; if ($LASTEXITCODE -ne 0) { Fail 'npm ci a Ã©chouÃ©.' } }
    npm run build
    if ($LASTEXITCODE -ne 0) { Fail 'La construction de la console a Ã©chouÃ©.' }
  } finally { Pop-Location }
} else {
  Step 'Console web dÃ©jÃ  construite (utilisez -BuildWeb pour la refaire)'
}

# --- 6. RÃ©sumÃ© ---------------------------------------------------------------
$oauthCli = [bool]($githubId -and $githubSecret)
$oauthWeb = [bool]((Get-Var 'MAGENTOS_OAUTH_GITHUB_WEB_CLIENT_ID') -and (Get-Var 'MAGENTOS_OAUTH_GITHUB_WEB_CLIENT_SECRET'))
Write-Host ''
Write-Host "  Console        $origin/   (ouvrez bien 127.0.0.1, pas localhost)" -ForegroundColor Green
Write-Host "  Jeton          MAGENTOS_OPERATOR_TOKEN de .env"
Write-Host "  Base           $((Get-Var 'DATABASE_URL') -replace '://[^@]*@', '://***@')"
Write-Host "  Worker         $(if ((Get-Var 'MAGENTOS_EMBEDDED_WORKER') -in 'true','1') { 'embarquÃ© dans l''API' } else { 'non lancÃ© : lancez magentos-worker Ã  part' })"
Write-Host "  OAuth GitHub   CLI: $(if ($oauthCli) { 'prÃªt' } else { 'non configurÃ©' })   Web: $(if ($oauthWeb) { 'prÃªt' } else { 'non configurÃ©' })   scopes: $(Get-Var 'MAGENTOS_OAUTH_GITHUB_SCOPES')"
if ($oauthWeb) { Write-Host "  Rappel web     $(Get-Var 'MAGENTOS_OAUTH_GITHUB_WEB_REDIRECT_URI')   (Ã  dÃ©clarer dans l'app GitHub)" }
if (-not $oauthCli) {
  Warn "MAGENTOS_OAUTH_GITHUB_CLIENT_ID et _CLIENT_SECRET ne sont pas dans .env : Â« Connect GitHub Â» sera refusÃ©."
}
Write-Host ''

if ($DryRun) { Write-Host 'Simulation terminÃ©e (-DryRun): l''API n''a pas Ã©tÃ© lancÃ©e.'; exit 0 }

# --- 7. Lancement ------------------------------------------------------------
Step 'cargo run --package magentos-api --features console   (Ctrl+C pour arrÃªter)'
cargo run --package magentos-api --features console
exit $LASTEXITCODE
