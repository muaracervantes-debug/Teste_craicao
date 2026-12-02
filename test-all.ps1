[CmdletBinding()]
param(
    [ValidateRange(1, 1000)]
    [int]$Repeats = 20
)

$ProjectRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$CsvFiles = @(
    "benchmark_results.csv",
    "benchmark_partial_update.csv",
    "benchmark_boundary_update.csv",
    "benchmark_parallel_results.csv",
    "benchmark_memory.csv",
    "benchmark_gpu_update_results.csv"
)

function Invoke-CargoStep {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Name,

        [Parameter(Mandatory = $true)]
        [string[]]$Arguments
    )

    Write-Host ""
    Write-Host "=== $Name ===" -ForegroundColor Cyan
    Write-Host ("cargo " + ($Arguments -join " "))

    & cargo @Arguments
    $ExitCode = $LASTEXITCODE

    if ($ExitCode -ne 0) {
        throw "A etapa '$Name' falhou. Código de saída: $ExitCode."
    }
}

Push-Location $ProjectRoot
try {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw "Cargo não foi encontrado. Instale o Rust e abra um terminal com cargo no PATH."
    }

    Write-Host "Projeto: $ProjectRoot"
    Write-Host "Repetições dos benchmarks: $Repeats"

    # Formata o código e confirma que não restaram diferenças de formatação.
    Invoke-CargoStep -Name "Formatar código Rust" -Arguments @("fmt", "--all")
    Invoke-CargoStep -Name "Verificar formatação" -Arguments @("fmt", "--all", "--", "--check")

    # Testes automatizados e validação de compilação.
    Invoke-CargoStep -Name "Testes automatizados" -Arguments @("test", "--all-targets")
    Invoke-CargoStep -Name "Verificação de compilação" -Arguments @("check", "--all-targets")
    Invoke-CargoStep -Name "Build Release" -Arguments @("build", "--release", "--bin", "teste_craicao")

    # Apaga resultados anteriores para não confundir arquivos antigos com novos.
    foreach ($CsvFile in $CsvFiles) {
        Remove-Item -LiteralPath $CsvFile -Force -ErrorAction SilentlyContinue
    }

    # Executa benchmarks CPU, atualizações, paralelismo, RAM e GPU.
    Invoke-CargoStep -Name "Todos os benchmarks (CPU, atualizações, paralelo, RAM e GPU)" -Arguments @(
        "run", "--release", "--", "--benchmark-all", "--repeats", $Repeats.ToString()
    )

    # Confirma que todos os relatórios foram realmente produzidos nesta execução.
    Write-Host ""
    Write-Host "=== Validar arquivos CSV ===" -ForegroundColor Cyan
    foreach ($CsvFile in $CsvFiles) {
        if (-not (Test-Path -LiteralPath $CsvFile -PathType Leaf)) {
            throw "O benchmark não gerou o arquivo esperado: $CsvFile."
        }

        $FirstLines = @(Get-Content -LiteralPath $CsvFile -TotalCount 2)
        if ($FirstLines.Count -lt 2) {
            throw "O arquivo CSV está vazio ou contém somente o cabeçalho: $CsvFile."
        }

        if (-not (Select-String -LiteralPath $CsvFile -SimpleMatch "sbgm" -Quiet)) {
            throw "O arquivo $CsvFile não contém resultados do SBGM."
        }

        Write-Host "[OK] $CsvFile" -ForegroundColor Green
    }

    Write-Host ""
    Write-Host "TODAS AS ETAPAS FORAM CONCLUÍDAS." -ForegroundColor Green
    Write-Host "Os seis CSVs estão na pasta raiz do projeto."
}
catch {
    Write-Host ""
    Write-Host "TESTE INTERROMPIDO: $($_.Exception.Message)" -ForegroundColor Red
    exit 1
}
finally {
    Pop-Location
}
