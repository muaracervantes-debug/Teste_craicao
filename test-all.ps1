[CmdletBinding()]
param(
    [ValidateRange(1, 1000)]
    [int]$Repeats = 20
)

$ProjectRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$ReportPath = Join-Path $ProjectRoot "benchmark_report.json"
$CsvFiles = @(
    "benchmark_results.csv",
    "benchmark_partial_update.csv",
    "benchmark_boundary_update.csv",
    "benchmark_parallel_results.csv",
    "benchmark_memory.csv",
    "benchmark_gpu_update_results.csv"
)
$BenchmarkSections = @(
    @{
        Key = "full_meshing"
        File = "benchmark_results.csv"
        Description = "Full-world mesh construction CPU timing and generated geometry."
    },
    @{
        Key = "partial_update"
        File = "benchmark_partial_update.csv"
        Description = "CPU remeshing time after changing one block inside a chunk."
    },
    @{
        Key = "boundary_update"
        File = "benchmark_boundary_update.csv"
        Description = "CPU remeshing time for a changed chunk and its loaded face-neighbors."
    },
    @{
        Key = "parallel_meshing"
        File = "benchmark_parallel_results.csv"
        Description = "Sequential and parallel mesh construction with different worker counts."
    },
    @{
        Key = "ram_usage"
        File = "benchmark_memory.csv"
        Description = "Sampled process resident memory while full chunk meshes are constructed."
    },
    @{
        Key = "gpu_update"
        File = "benchmark_gpu_update_results.csv"
        Description = "CPU mesh building, GPU buffer creation, upload submission and wait timings."
    }
)
$CompletedSteps = @()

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

    $script:CompletedSteps += [pscustomobject]@{
        name = $Name
        command = "cargo " + ($Arguments -join " ")
        status = "passed"
    }
}

function Convert-CsvValue {
    param([AllowNull()][string]$Value)

    if ([string]::IsNullOrWhiteSpace($Value)) {
        return $null
    }

    $IntegerValue = 0L
    if ([long]::TryParse(
        $Value,
        [System.Globalization.NumberStyles]::Integer,
        [System.Globalization.CultureInfo]::InvariantCulture,
        [ref]$IntegerValue
    )) {
        return $IntegerValue
    }

    $FloatValue = 0.0
    if ([double]::TryParse(
        $Value,
        [System.Globalization.NumberStyles]::Float,
        [System.Globalization.CultureInfo]::InvariantCulture,
        [ref]$FloatValue
    )) {
        return $FloatValue
    }

    if ($Value -eq "true") { return $true }
    if ($Value -eq "false") { return $false }

    return $Value
}

function Import-BenchmarkSection {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Key,

        [Parameter(Mandatory = $true)]
        [string]$FileName,

        [Parameter(Mandatory = $true)]
        [string]$Description
    )

    $CsvPath = Join-Path $ProjectRoot $FileName
    if (-not (Test-Path -LiteralPath $CsvPath -PathType Leaf)) {
        throw "Arquivo de benchmark não encontrado: $FileName."
    }

    $CsvRows = @(Import-Csv -LiteralPath $CsvPath)
    if ($CsvRows.Count -eq 0) {
        throw "O CSV está vazio ou contém somente o cabeçalho: $FileName."
    }

    $Headers = @($CsvRows[0].PSObject.Properties.Name)
    $NormalizedRows = @(
        foreach ($CsvRow in $CsvRows) {
            $Record = [ordered]@{}
            foreach ($Property in $CsvRow.PSObject.Properties) {
                $Record[$Property.Name] = Convert-CsvValue -Value ([string]$Property.Value)
            }
            [pscustomobject]$Record
        }
    )

    $ContainsSbgm = $false
    foreach ($Row in $NormalizedRows) {
        foreach ($Property in $Row.PSObject.Properties) {
            if ($Property.Value -is [string] -and $Property.Value -eq "sbgm") {
                $ContainsSbgm = $true
            }
        }
    }

    if (-not $ContainsSbgm) {
        throw "A seção '$Key' não contém resultados do SBGM: $FileName."
    }

    return [ordered]@{
        description = $Description
        source_file = $FileName
        row_count = $NormalizedRows.Count
        columns = $Headers
        rows = $NormalizedRows
    }
}

function Get-HardwareMetadata {
    $Info = [ordered]@{
        operating_system = [Environment]::OSVersion.VersionString
        architecture = $(if ([Environment]::Is64BitOperatingSystem) { "x64" } else { "x86" })
        logical_processors = [Environment]::ProcessorCount
        processor = $null
        total_physical_ram_bytes = $null
        gpu_adapters = @()
    }

    if (Get-Command Get-CimInstance -ErrorAction SilentlyContinue) {
        try {
            $Cpu = Get-CimInstance -ClassName Win32_Processor | Select-Object -First 1
            if ($null -ne $Cpu) {
                $Info.processor = $Cpu.Name
            }

            $Computer = Get-CimInstance -ClassName Win32_ComputerSystem
            if ($null -ne $Computer) {
                $Info.total_physical_ram_bytes = [long]$Computer.TotalPhysicalMemory
            }

            $Info.gpu_adapters = @(
                Get-CimInstance -ClassName Win32_VideoController |
                    ForEach-Object { $_.Name }
            )
        }
        catch {
            # Hardware metadata is supplementary; benchmark results remain valid.
            $Info.hardware_query_warning = $_.Exception.Message
        }
    }

    return $Info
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

    # Remove resultados de execuções anteriores para impedir mistura de dados.
    Remove-Item -LiteralPath $ReportPath -Force -ErrorAction SilentlyContinue
    foreach ($CsvFile in $CsvFiles) {
        Remove-Item -LiteralPath (Join-Path $ProjectRoot $CsvFile) -Force -ErrorAction SilentlyContinue
    }

    # Executa todos os benchmarks, inclusive RAM e GPU.
    Invoke-CargoStep -Name "Todos os benchmarks (CPU, atualizações, paralelo, RAM e GPU)" -Arguments @(
        "run", "--release", "--", "--benchmark-all", "--repeats", $Repeats.ToString()
    )

    # Importa cada CSV para uma seção nomeada. As colunas numéricas são convertidas
    # em números JSON, preservando cada benchmark com seu próprio esquema.
    Write-Host ""
    Write-Host "=== Consolidar resultados ===" -ForegroundColor Cyan
    $Results = [ordered]@{}
    foreach ($Section in $BenchmarkSections) {
        $Results[$Section.Key] = Import-BenchmarkSection -Key $Section.Key -FileName $Section.File -Description $Section.Description
        Write-Host ("[OK] " + $Section.Key + ": " + $Results[$Section.Key].row_count + " linhas") -ForegroundColor Green
    }

    $Report = [ordered]@{
        format = "teste_craicao_benchmark_report"
        schema_version = 1
        generated_at_utc = [DateTime]::UtcNow.ToString("o")
        project = "Teste_craicao"
        repetitions = $Repeats
        algorithms = @("face_culling", "greedy", "binary_greedy", "sbgm")
        hardware = Get-HardwareMetadata
        validation = [ordered]@{
            all_passed = $true
            steps = $CompletedSteps
        }
        methodology = [ordered]@{
            numeric_csv_fields_are_json_numbers = $true
            each_benchmark_has_a_separate_named_section = $true
            ram_peak_is_sampled_process_resident_memory = $true
            gpu_memory_is_buffer_size_estimate_not_total_vram = $true
            note = "Each benchmark section preserves its original CSV columns. Values are not merged across different benchmark types."
        }
        benchmarks = $Results
    }

    $Json = $Report | ConvertTo-Json -Depth 12
    Set-Content -LiteralPath $ReportPath -Value $Json -Encoding UTF8

    # Reabre o relatório para validar JSON e conferir se todas as seções estão presentes.
    $ParsedReport = Get-Content -LiteralPath $ReportPath -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($ParsedReport.schema_version -ne 1) {
        throw "O relatório JSON não passou na validação do schema."
    }
    foreach ($Section in $BenchmarkSections) {
        if ($null -eq $ParsedReport.benchmarks.PSObject.Properties[$Section.Key]) {
            throw "A seção '$($Section.Key)' não foi encontrada no relatório final."
        }
    }

    # Os CSVs são intermediários; o usuário recebe somente o relatório consolidado.
    foreach ($CsvFile in $CsvFiles) {
        Remove-Item -LiteralPath (Join-Path $ProjectRoot $CsvFile) -Force
    }

    Write-Host ""
    Write-Host "RELATÓRIO ÚNICO GERADO E VALIDADO:" -ForegroundColor Green
    Write-Host $ReportPath -ForegroundColor Green
    Write-Host "Todas as seis categorias estão separadas dentro de benchmark_report.json."
}
catch {
    Write-Host ""
    Write-Host "TESTE INTERROMPIDO: $($_.Exception.Message)" -ForegroundColor Red
    exit 1
}
finally {
    Pop-Location
}
