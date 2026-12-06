#requires -Version 7.0
<#
.SYNOPSIS
Verify actual packed AppWrap modules in a new independent offline consumer.
.NOTES
Executable verification: run only after the controller opens the implementation-complete gate.
No installer/backend/application payload is executed. Uses local package feeds/cache only.
#>
param(
    [Parameter(Mandatory)][string]$PackageOutputDirectory,
    [Parameter(Mandatory)][string]$ConsumerDirectory,
    [string]$PackageCache,
    [string]$ToolkitRoot
)
$ErrorActionPreference='Stop'
if(-not $IsWindows){throw 'PowerShell 7 on Windows is required.'}
$selectedConsumerOptions=@{PackageCache=$PackageCache;ToolkitRoot=$ToolkitRoot}
. (Join-Path $PSScriptRoot 'Publish-AppWrap.ps1') -LoadFunctionsOnly
$PackageCache=$selectedConsumerOptions.PackageCache;$ToolkitRoot=$selectedConsumerOptions.ToolkitRoot
$repository=[IO.Path]::GetFullPath((Split-Path $PSScriptRoot -Parent))
$PackageOutputDirectory=Assert-NewArtifactDirectory $PackageOutputDirectory $repository
$ConsumerDirectory=Assert-NewArtifactDirectory $ConsumerDirectory $repository
if(Test-ArtifactOverlap $PackageOutputDirectory $ConsumerDirectory){throw 'Package and independent consumer paths must be separate.'}
if(-not $PackageCache){$PackageCache=if($env:NUGET_PACKAGES){$env:NUGET_PACKAGES}else{Join-Path $env:USERPROFILE '.nuget/packages'}}
$PackageCache=Assert-ArtifactLocalPath $PackageCache
if(-not [IO.Directory]::Exists($PackageCache)){throw 'An existing local package cache is required.'}
if((Test-ArtifactOverlap $PackageOutputDirectory $PackageCache) -or (Test-ArtifactOverlap $ConsumerDirectory $PackageCache)){throw 'Consumer/package output must not overlap the developer package cache.'}
if(-not $ToolkitRoot){$ToolkitRoot=Join-Path (Split-Path $repository -Parent) 'DevTools'}
$version=Get-ArtifactVersion $repository
[xml]$properties=[IO.File]::ReadAllText((Join-Path $repository 'Directory.Build.props'))
$targetFramework=[string](@($properties.Project.PropertyGroup.TargetFramework|Where-Object{$_})[0])
if($targetFramework -notmatch '^net[0-9]+[.][0-9]+-windows$'){throw 'Unexpected declared target framework.'}
Initialize-ArtifactFileIO
$packageParent=$null;$consumerParent=$null
$dotnet=(Get-Command dotnet.exe -CommandType Application -ErrorAction Stop).Source
$evidence=[Collections.Generic.List[object]]::new();$prior=@{}
function Run-Dotnet([string[]]$Arguments,[string]$Label){
    $result=Invoke-ArtifactCommand $dotnet $Arguments $repository $ConsumerDirectory $Label $ToolkitRoot
    $evidence.Add($result)
}
try{
    $packageParent=[AppWrapArtifactIO]::Open([IO.Path]::GetDirectoryName($PackageOutputDirectory),$true)
    $consumerParent=[AppWrapArtifactIO]::Open([IO.Path]::GetDirectoryName($ConsumerDirectory),$true)
    $null=[IO.Directory]::CreateDirectory($PackageOutputDirectory);$null=[IO.Directory]::CreateDirectory($ConsumerDirectory)
    $prior=Set-ArtifactOfflineEnvironment (Join-Path $ConsumerDirectory 'sdk-home') $PackageCache
    $emptyFeed=Join-Path $ConsumerDirectory 'empty-feed';$null=[IO.Directory]::CreateDirectory($emptyFeed)
    $offlineConfig=Join-Path $ConsumerDirectory 'Offline.Config';Write-ArtifactNuGetConfig $offlineConfig @($emptyFeed)
    $artifacts=Join-Path $ConsumerDirectory 'module-artifacts'
    $artifactProperties=@('-p:NuGetAudit=false','-p:UseArtifactsOutput=true',"-p:ArtifactsPath=$artifacts")
    foreach($module in @('Core','Generators','Imaging','Build')){
        $project=Join-Path $repository "AppWrap.$module/AppWrap.$module.csproj"
        Run-Dotnet (@('restore',$project,'--configfile',$offlineConfig,'--packages',$PackageCache)+$artifactProperties) "restore-$module"
        Run-Dotnet (@('pack',$project,'-c','Release','--no-restore','-o',$PackageOutputDirectory)+$artifactProperties) "pack-$module"
    }
    $consumerProjectContents = @'
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><OutputType>Exe</OutputType><TargetFramework>__TARGET_FRAMEWORK__</TargetFramework><UseWPF>true</UseWPF><EnableDefaultCompileItems>false</EnableDefaultCompileItems><ImplicitUsings>enable</ImplicitUsings><Nullable>enable</Nullable><TreatWarningsAsErrors>true</TreatWarningsAsErrors><NuGetAudit>false</NuGetAudit></PropertyGroup>
  <ItemGroup><Compile Include="Program.cs"/></ItemGroup>
  <ItemGroup><PackageReference Include="AppWrap.Core" Version="__PACKAGE_VERSION__"/><PackageReference Include="AppWrap.Generators" Version="__PACKAGE_VERSION__"/><PackageReference Include="AppWrap.Imaging" Version="__PACKAGE_VERSION__"/><PackageReference Include="AppWrap.Build" Version="__PACKAGE_VERSION__"/></ItemGroup>
</Project>
'@
    $consumerProjectContents = $consumerProjectContents.Replace('__TARGET_FRAMEWORK__',$targetFramework).Replace('__PACKAGE_VERSION__',$version)
    Set-Content -LiteralPath (Join-Path $ConsumerDirectory 'Consumer.csproj') -Value $consumerProjectContents
    $consumerProgram = @'
using AppWrap.Core;
using AppWrap.Generators;
using AppWrap.Imaging;
using AppWrap.Build;
using AppWrap.Core.Projects;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.TestHarness;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Build.Audit;
using System.IO;

internal static class Program
{
    [STAThread]
    private static void Main()
    {
        var root = Path.Combine(AppContext.BaseDirectory, "owned-smoke");
        Directory.CreateDirectory(root);
        var previewPath = Path.Combine(root, "uncreated-parent", "planned-project");
        (string Root, string Name, string AppId, string SpecVersion) preview = ProjectScaffolder.PlanBlank(previewPath, "Packed Preview", null);
        Check(preview.Root == Path.GetFullPath(previewPath) && preview.Name == "Packed Preview" && preview.AppId == "PackedPreviewPortable"
            && preview.SpecVersion == PafLayout.DefaultPafSpecVersion && !Directory.Exists(Path.GetDirectoryName(previewPath)), "packed exact public PlanBlank API is read-only");
        var scaffoldPath = Path.Combine(root, "created-project");
        var scaffold = ProjectScaffolder.CreateBlank(scaffoldPath, "Packed Scaffold", advancedMode: true, token: CancellationToken.None);
        Check(scaffold.Root == scaffoldPath && scaffold.Project.Authoring?.Complexity == ComplexityMode.Advanced
            && File.Exists(ProjectStore.PathFor(scaffoldPath)), "packed existing CreateBlank API retains canonical creation");
        var pafInspectionBefore = TreeState(scaffoldPath);
        var pafInspection = PafCompatibilityAdapter.Inspect(scaffoldPath);
        Check(pafInspection.ContractVersion == 1
            && pafInspection.AssessmentScope == "static-only"
            && pafInspection.Status == PafCompatibilityAdapter.StatusReviewRequired
            && pafInspection.Diagnostics.Any(d => d.Severity == PafDiagnosticSeverity.Warning)
            && pafInspection.Root == Path.GetFullPath(scaffoldPath)
            && pafInspection.ProjectFilePresent
            && pafInspection.ProjectName == "Packed Scaffold"
            && pafInspection.TargetPafSpecVersion == PafLayout.DefaultPafSpecVersion
            && pafInspection.Toolchain.PafSpecVersion == "3.9"
            && pafInspection.Toolchain.InstallerVersion == "3.9.24"
            && pafInspection.Toolchain.LauncherVersion == "2.2.9"
            && pafInspection.RuntimeQualification == "not-assessed",
            "packed Core PAF adapter exposes versioned static contract and pinned tools");
        Check(TreeState(scaffoldPath) == pafInspectionBefore,
            "packed Core PAF inspection leaves project files unchanged");
        var source = Path.Combine(root, "payload"); Directory.CreateDirectory(source);
        File.WriteAllText(Path.Combine(source, "Sample.exe"), "Inert fixture; never executed.");
        var output = Path.Combine(root, "existing.exe"); File.WriteAllText(output, "Preserve me");
        var input = new AppWrapInput(source, "Packed Consumer", "1.2", "Sample.exe", true, false, output);
        InputRules.Validate(input);
        Check(InputRules.PackageVersion("1.2") == "1.2.0.0", "packed Core version contract");
        Check(StandardInstallerOptions.Normalize(input.StandardOptions) == new StandardInstallerOptions(), "packed additive standard options defaults");
        var options = new StandardInstallerOptions(false, true, true, "http://127.0.0.1:18765/packed");
        Check(StandardInstallerOptions.Normalize(options).DeveloperWebsite == "http://127.0.0.1:18765/packed", "packed pure website validation");
        Check(InputRules.Executables(source).Single() == "Sample.exe", "packed Core discovery");
        Check(PackageNaming.GetFileName("Packed Consumer", "1.2", OutputMode.Standard) == "Packed Consumer-1.2-Setup.exe", "packed canonical standard filename");
        Check(PackageNaming.GetFileName("Packed Consumer", "1.2", OutputMode.PortableApps, PackageNamingStyle.NameSetupVersion) == "Packed Consumer-Portable-1.2.paf.exe", "packed canonical portable filename");
        var script = InnoSetupGenerator.Generate(input, source, root);
        Check(script.Contains("PrivilegesRequired=lowest") && script.Contains("Sample.exe"), "packed standard generator");
        var optionalScript = InnoSetupGenerator.Generate(input with { StandardOptions = options }, source, root);
        Check(optionalScript.Contains("StartupOffered = True") && optionalScript.Contains("skipifsilent unchecked") && !optionalScript.Contains("Flags: nowait postinstall"), "packed standard finish choices");
        var metadata = PortableAppsGenerator.Generate(input);
        Check(metadata.Contains("PackageVersion=1.2.0.0") && metadata.Contains("[Control]"), "packed portable generator");
        var icons = Path.Combine(root, "icons"); ImageAssets.WriteIcons(null, icons);
        Check(ImageAssets.Load(Path.Combine(icons, "appicon_32.png")).PixelWidth == 32, "packed image loading");
        using (var reader = new BinaryReader(File.OpenRead(Path.Combine(icons, "appicon.ico"))))
        { Check(reader.ReadUInt16() == 0 && reader.ReadUInt16() == 1 && reader.ReadUInt16() >= 6, "packed multi-frame icon"); }
        var bmp = Path.Combine(root, "sidebar.bmp"); ImageAssets.WriteSidebar(Path.Combine(icons, "appicon_128.png"), bmp);
        using (var reader = new BinaryReader(File.OpenRead(bmp)))
        { reader.BaseStream.Position = 18; Check(reader.ReadInt32() == 164 && Math.Abs(reader.ReadInt32()) == 314, "packed sidebar dimensions"); reader.BaseStream.Position = 28; Check(reader.ReadUInt16() == 24, "packed sidebar color depth"); }
        var automaticInput = Path.Combine(root, "automatic-inert.zip");
        using (var archive = System.IO.Compression.ZipFile.Open(automaticInput, System.IO.Compression.ZipArchiveMode.Create))
        using (var writer = new StreamWriter(archive.CreateEntry("readme.txt").Open())) writer.Write("Original inert packed API input; never executed.");
        var automaticDestination = Path.Combine(root, "automatic-output"); var automaticState = Path.Combine(root, "automatic-state");
        IPortabilizationService automatic = new PortabilizationService(Path.Combine(root, "missing-automatic-tools"), automaticState, new NoExecutionSandbox());
        var automaticRequest = new PortabilizationRequest(automaticInput, automaticDestination) { InstallerArguments = [] };
        var beforePlan = Directory.GetFileSystemEntries(root, "*", SearchOption.AllDirectories).Order(StringComparer.Ordinal).ToArray();
        PortabilizationPlan automaticPlan = automatic.PlanAsync(automaticRequest).GetAwaiter().GetResult();
        Check(automaticPlan.Request.Target == OutputMode.PafPackage && !automaticPlan.CanExecute
            && automaticPlan.InputFamily == PortabilizationInputFamily.PortableArchive && automaticPlan.Actions.Length > 0
            && !Directory.Exists(automaticDestination) && !Directory.Exists(automaticState)
            && beforePlan.SequenceEqual(Directory.GetFileSystemEntries(root, "*", SearchOption.AllDirectories).Order(StringComparer.Ordinal)),
            "packed autonomous DTO/interface/service real Plan is read-only and never executes a vendor");
        var service = new BuildService(Path.Combine(root, "tools"), Path.Combine(root, "state"));
        using var cancelled = new CancellationTokenSource(); cancelled.Cancel();
        try { service.BuildAsync(input, cancelled.Token).GetAwaiter().GetResult(); throw new Exception("Cancellation was ignored"); }
        catch (OperationCanceledException) { }
        Check(File.ReadAllText(output) == "Preserve me", "packed build cancellation preserves output");
        bool invalidPairRejected = false;
        try { service.BuildBothAsync(input, input, CancellationToken.None).GetAwaiter().GetResult(); }
        catch (UserInputException) { invalidPairRejected = true; }
        Check(invalidPairRejected && File.ReadAllText(output) == "Preserve me", "packed paired build rejects invalid mode pair without engine execution");
        var session = ProjectSession.Open(source);
        session.Authoring.Complexity = ComplexityMode.Advanced;
        session.Authoring.SourceKind = ProjectSourceKind.RawApplicationFolder;
        var draft = session.AddDocument("packed-draft", "Other/Source/notes.txt", "text", "Exact unsaved draft");
        var snapshot = session.CreateSnapshot(); draft.Text = "Later edit";
        Check(snapshot.Documents.Any(d => d.Text == "Exact unsaved draft"), "packed canonical immutable project snapshot");
        session.SaveAs(Path.Combine(root, "saved", "project.json"));
        var reopened = ProjectSession.OpenFile(session.ProjectFilePath);
        Check(reopened.Authoring.Complexity == ComplexityMode.Advanced && reopened.Documents.Any(d => d.Text == "Later edit"), "packed complete project session persistence");
        var policy = OrganizationBuildPolicy.Parse("{\"SchemaVersion\":1,\"AllowedOutputs\":[\"Standard\"],\"MaximumSourceBytes\":1024}");
        Check(policy.Validate(snapshot, [input], 2048).Any(d => d.Severity == BuildDiagnosticSeverity.Error), "packed organization policy narrows builds");
        var planner = new BuildPlanningService(Path.Combine(root, "missing-tools"), Path.Combine(root, "planning-state"));
        var rejectedPlan = planner.CreatePlanAsync(BuildPlanningService.SnapshotFromInputs(input)).GetAwaiter().GetResult();
        Check(!rejectedPlan.CanBuild && !Directory.Exists(Path.Combine(root, "planning-state")), "packed canonical read-only plan refuses missing backend");
        var emptyHook = new ProjectDocumentDraft("empty", RuntimeSourcePolicy.InstallerPath, "nsh", "");
        Check(!RuntimeSourcePolicy.Validate(emptyHook, []).Any(), "packed closed source policy export");
        var brandingStage = Path.Combine(root, "branding-stage"); Directory.CreateDirectory(brandingStage);
        var capturedBranding = BrandingAssets.CaptureAsync(input, brandingStage, source, CancellationToken.None).GetAwaiter().GetResult();
        capturedBranding.Verify();
        Check(File.Exists(capturedBranding.ApplicationIconPath) && File.Exists(capturedBranding.SetupIconPath), "packed immutable captured branding");
        var incompleteReport = new TestReport(TestReport.CurrentSchemaVersion, "Packed", TestRunMode.Portable, "not executed", DateTimeOffset.UtcNow, 0, null, false, [], [], TestVerdict.Incomplete,
            Boundary: ObservationBoundary.HostObservation, CoverageIssues: [new("Filesystem", "Host", "fixture limited coverage")], LifetimeComplete: false, Cleanup: new("Unknown", [], []));
        Check(TestReport.FromJson(incompleteReport.ToJson()).Verdict == TestVerdict.Incomplete, "packed truthful observation/cleanup contract");
        var privateDiagnostic = new SandboxCapturePrivateDiagnostic("Registry", "OwnedReadFailure", "ReadValue", "PRIVATE-PACKED-ROOT", "PRIVATE-PACKED-KEY", typeof(IOException).FullName, "PRIVATE-PACKED-MESSAGE", unchecked((int)0x80070005), null, null);
        var legacyCheckpoint = new SandboxCaptureCheckpoint(Guid.NewGuid(), "AW_packed", new SandboxCaptureRoots(root, "owned-key", "owned-ipc"), PortabilizationStage.CapturingInstall, DateTimeOffset.UtcNow, [], [], [], true);
        Check(legacyCheckpoint.PrivateDiagnostics.Count == 0, "packed legacy checkpoint constructor retains empty private diagnostics");
        var diagnosticCheckpoint = legacyCheckpoint with { PrivateDiagnostics = [privateDiagnostic] };
        Check(System.Text.Json.JsonSerializer.Serialize(diagnosticCheckpoint).Contains("PRIVATE-PACKED-MESSAGE", StringComparison.Ordinal), "packed new diagnostic API remains serializable in private checkpoint artifacts");
        var ordinaryCaptureResult = System.Text.Json.JsonSerializer.Serialize(new PortabilizationResult(PortabilizationStage.Incomplete));
        Check(!ordinaryCaptureResult.Contains("PrivateDiagnostics", StringComparison.Ordinal) && !ordinaryCaptureResult.Contains("PRIVATE-PACKED", StringComparison.Ordinal), "packed ordinary result API has no private diagnostic projection");
        var legacyBox = new SandboxieBoxSpec("AW_packed", root);
        Check(legacyBox.RegistryDeletionMode == RegistryDeletionMode.LegacyRetained && legacyBox.RegistryValidationBranches.IsEmpty, "packed three-argument box constructor remains legacy");
        var validationBox = SandboxieBoxSpec.PackagedValidation(Path.Combine(root, "boxed-not-executed"), [@"HKCU\Software\Packed"]);
        Check(validationBox.RegistryDeletionMode == RegistryDeletionMode.PackagedValidationV2 && validationBox.RegistryValidationBranches.Single() == @"HKEY_CURRENT_USER\SOFTWARE\PACKED", "packed explicit restricted validation factory");
        var privateJournal = new SandboxRegistryDeletionJournal("Incomplete", new string('A', 64), 2, [new(@"HKEY_CURRENT_USER\SOFTWARE\PRIVATE-PACKED-MASK", null, "Shared", SandboxRegistryDeletionScope.AppBranch)]) { RawBytes = [1, 2] };
        Check(System.Text.Json.JsonSerializer.Serialize(legacyCheckpoint with { RegistryDeletionJournal = privateJournal }).Contains("PRIVATE-PACKED-MASK", StringComparison.Ordinal) && privateJournal.RawBytes.Length == 2, "packed private journal evidence DTO, not imported proof");
        var processOutcome = new SandboxRunOutcome(0, false, TimeSpan.Zero) { OwnedProcesses = [new(123, 456)] };
        Check(processOutcome.OwnedProcesses.Single().CreationFileTime == 456 && !processOutcome.OwnedProcessObservationsTruncated && new SandboxRunOutcome(0, false, TimeSpan.Zero).OwnedProcesses.IsEmpty, "packed additive owned-process observations preserve old outcome constructor");
        Check(!ordinaryCaptureResult.Contains("RegistryDeletionJournal", StringComparison.Ordinal) && !ordinaryCaptureResult.Contains("OwnedProcesses", StringComparison.Ordinal), "packed ordinary public result omits private journals and process identities");
        var bootstrapId = Guid.NewGuid();
        var bootstrapDescription = new SandboxRegistryEngineBootstrapBaseline(legacyCheckpoint.LeaseId, legacyCheckpoint.BoxName, legacyCheckpoint.Roots, new string('A',64), "PRIVATE-PACKED-BOOTSTRAP", new string('B',64), bootstrapId, legacyCheckpoint.CapturedAt, []);
        Check(System.Text.Json.JsonSerializer.Serialize(legacyCheckpoint with { CheckpointId = bootstrapId, RegistryEngineBootstrapBaseline = bootstrapDescription }).Contains("PRIVATE-PACKED-BOOTSTRAP", StringComparison.Ordinal), "packed bootstrap DTO remains private descriptive evidence, not provider issuance");
        Check(legacyCheckpoint.CheckpointId == Guid.Empty && !ordinaryCaptureResult.Contains("RegistryEngineBootstrapBaseline", StringComparison.Ordinal), "packed legacy checkpoint ABI and ordinary result retain their boundary");
        Check(typeof(ProcessRunner).GetMethod("RunAsync") != null, "packed process adapter export");
        Console.WriteLine("PASS: all four actual packed modules consumed without project references.");
    }
    private sealed class NoExecutionSandbox : ISandboxProvider
    {
        public bool IsAvailable => false;
        public Task<SandboxRunOutcome> RunAsync(SandboxieBoxSpec spec, string executable, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken token)
            => throw new Exception("Packed Plan must not execute any process");
        public IReadOnlyList<string> HarvestFiles(SandboxieBoxSpec spec) => throw new Exception("Packed Plan must not capture");
        public RegistrySnapshot CaptureBoxRegistry(SandboxieBoxSpec spec, CancellationToken token) => throw new Exception("Packed Plan must not inspect host registry");
    }
    private static string TreeState(string folder)
    {
        var entries = Directory.GetFileSystemEntries(folder, "*", SearchOption.AllDirectories)
            .Order(StringComparer.OrdinalIgnoreCase).ToArray();
        return string.Join("\n", entries.Select(path =>
        {
            var relative = Path.GetRelativePath(folder, path).Replace('\\', '/');
            if (Directory.Exists(path)) return "D:" + relative;
            using var stream = File.OpenRead(path);
            var digest = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(stream));
            return "F:" + relative + ":" + stream.Length + ":" + digest;
        }));
    }
    private static void Check(bool success, string description)
    { if (!success) throw new Exception(description); Console.WriteLine("PASS: " + description); }
}
'@
    Set-Content -LiteralPath (Join-Path $ConsumerDirectory 'Program.cs') -Value $consumerProgram
    $consumerPackages=Join-Path $ConsumerDirectory 'packages'
    $consumerConfig=Join-Path $ConsumerDirectory 'NuGet.Config'
    Write-ArtifactNuGetConfig $consumerConfig @($PackageOutputDirectory,$PackageCache)
    $consumerProject=Join-Path $ConsumerDirectory 'Consumer.csproj'
    Run-Dotnet @('restore',$consumerProject,'--configfile',$consumerConfig,'--packages',$consumerPackages,'-p:NuGetAudit=false') 'restore-consumer'
    foreach($module in @('core','generators','imaging','build')){
        $produced=Join-Path $PackageOutputDirectory "AppWrap.$module.$version.nupkg"
        $consumed=Join-Path $consumerPackages "appwrap.$module/$version/appwrap.$module.$version.nupkg"
        if(-not [IO.File]::Exists($consumed) -or (Get-FileHash -LiteralPath $produced -Algorithm SHA256).Hash -ne (Get-FileHash -LiteralPath $consumed -Algorithm SHA256).Hash){throw "Consumer did not restore the actual new packed module: $module"}
    }
    Run-Dotnet @('build',$consumerProject,'-c','Release','--no-restore','-p:NuGetAudit=false') 'build-consumer'
    Run-Dotnet @('run','--project',$consumerProject,'-c','Release','--no-build','--no-restore') 'run-consumer'
    $packages=Get-ChildItem -LiteralPath $PackageOutputDirectory -Filter '*.nupkg' -File|ForEach-Object{[pscustomobject]@{Path=$_.FullName;Sha256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash}}
    @{Passed=$true;Version=$version;PackageDirectory=$PackageOutputDirectory;ConsumerDirectory=$ConsumerDirectory;Packages=@($packages);Steps=@($evidence)}|ConvertTo-Json -Depth 8|Set-Content -LiteralPath (Join-Path $ConsumerDirectory 'result.json')
    Write-Output "Packed consumer evidence: $(Join-Path $ConsumerDirectory 'result.json')"
}catch{
    $primaryFailure=$_
    try{if([IO.Directory]::Exists($ConsumerDirectory)){@{Passed=$false;Version=$version;Error=$primaryFailure.Exception.Message;Steps=@($evidence)}|ConvertTo-Json -Depth 8|Set-Content -LiteralPath (Join-Path $ConsumerDirectory 'result.json')}}catch{}
    throw $primaryFailure
}finally{
    Restore-ArtifactEnvironment $prior;if($packageParent){$packageParent.Dispose()};if($consumerParent){$consumerParent.Dispose()}
}
