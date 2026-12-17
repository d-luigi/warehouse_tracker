param(
    [ValidateSet("start", "stop")]
    [string]$Action = "start"
)

$ErrorActionPreference = "Stop"
$postgresBin = "C:\Program Files\PostgreSQL\18\bin"
$dataDirectory = Join-Path $PSScriptRoot "local-db"
$pgCtl = Join-Path $postgresBin "pg_ctl.exe"
$initDb = Join-Path $postgresBin "initdb.exe"
$createDb = Join-Path $postgresBin "createdb.exe"
$psql = Join-Path $postgresBin "psql.exe"

if (-not (Test-Path -LiteralPath $pgCtl)) {
    throw "PostgreSQL 18 tools were not found under $postgresBin. Install PostgreSQL 18 or update `$postgresBin in this script."
}

if ($Action -eq "stop") {
    & $pgCtl -D $dataDirectory stop -m fast
    exit $LASTEXITCODE
}

if (-not (Test-Path -LiteralPath (Join-Path $dataDirectory "PG_VERSION"))) {
    & $initDb -D $dataDirectory -U warehouse --auth-local=trust --auth-host=trust
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

& $pgCtl -D $dataDirectory status *> $null
if ($LASTEXITCODE -ne 0) {
    $logFile = Join-Path $dataDirectory "postgres.log"
    & $pgCtl -D $dataDirectory -l $logFile -o "-h 127.0.0.1 -p 5433" start
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$exists = & $psql -h 127.0.0.1 -p 5433 -U warehouse -d postgres -tAc "SELECT 1 FROM pg_database WHERE datname='warehouse'"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if ($exists.Trim() -ne "1") {
    & $createDb -h 127.0.0.1 -p 5433 -U warehouse warehouse
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Write-Output "Local database is ready: postgres://warehouse@127.0.0.1:5433/warehouse?sslmode=disable"
