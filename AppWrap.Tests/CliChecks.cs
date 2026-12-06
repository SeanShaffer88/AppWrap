using System.IO;
using System.Text.Json;
using AppWrap.Build;
using AppWrap.Cli;
using AppWrap.Core;
using AppWrap.Core.Projects;

/// <summary>
/// Command-line interface checks: the parse layer (flags, defaults, usage
/// errors, project/flag precedence), the JSON envelope of a validate run
/// against a scaffolded fixture project, a config get/set round-trip through
/// the router, a profile validation, and a dry-run build that must write
/// nothing. The router is driven directly with a temporary environment, so
/// no console and no packaging backend is involved.
/// </summary>
internal static class CliChecks
{
    public static async Task RunAsync(string evidence, Action<string, bool> check, Action<string, Action> reject, string? backendRoot = null)
    {
        void RejectUsage(string name, Action action)
        {
            try { action(); } catch (CliUsageException) { check(name, true); return; }
            throw new Exception("FAIL: accepted " + name);
        }

        // --- Parsing -------------------------------------------------------
        var parsed = CliArguments.Parse(["build", "--source", "C:\\Apps\\Foo", "--mode", "portable", "--no-desktop", "--json"]);
        check("cli parse command and globals", parsed.CommandKey == "build" && parsed.Json && !parsed.DryRun);
        var options = BuildCommandOptions.FromInvocation(parsed);
        check("cli parse options", options.Source == "C:\\Apps\\Foo" && options.Mode == "portable"
            && options.Desktop == false && options.StartMenu == null && options.RunAfter == null);
        var bare = BuildCommandOptions.FromInvocation(CliArguments.Parse(["build", "--source", "X"]));
        check("cli build defaults", bare.Mode == "installer" && bare.Style == PackageNamingStyle.NameVersionSetup && !bare.Overwrite);
        check("cli parse subcommand", CliArguments.Parse(["project", "validate", "Somewhere"]).CommandKey == "project validate");
        check("cli parse PAF inspection subcommand", CliArguments.Parse(["paf", "inspect", "Somewhere"]).CommandKey == "paf inspect");
        check("cli parse equals form", CliArguments.Parse(["build", "--source=X"]).Value("source") == "X");
        check("cli build version option shadows global flag", BuildCommandOptions.FromInvocation(
            CliArguments.Parse(["build", "--source", "X", "--version", "2.5"])).Version == "2.5");
        check("cli global version flag elsewhere", CliArguments.Parse(["--version"]).Version
            && CliArguments.Parse(["project", "validate", "X", "--version"]).Version);
        RejectUsage("cli unknown flag rejected", () => CliArguments.Parse(["build", "--bogus"]));
        RejectUsage("cli unknown command rejected", () => CliArguments.Parse(["frobnicate"]));
        RejectUsage("cli missing subcommand rejected", () => CliArguments.Parse(["project"]));
        RejectUsage("cli unknown subcommand rejected", () => CliArguments.Parse(["project", "frobnicate", "X"]));
        RejectUsage("cli missing option value rejected", () => CliArguments.Parse(["build", "--source"]));
        RejectUsage("cli duplicate option rejected", () => CliArguments.Parse(["build", "--source", "A", "--source", "B"]));
        RejectUsage("cli missing positional rejected", () => CliArguments.Parse(["config", "get", "Only", "Three", "Args"]));
        RejectUsage("cli conflicting flags rejected", () => BuildCommandOptions.FromInvocation(
            CliArguments.Parse(["build", "--source", "X", "--start-menu", "--no-start-menu"])));
        RejectUsage("cli bad mode rejected", () => BuildCommandOptions.FromInvocation(
            CliArguments.Parse(["build", "--source", "X", "--mode", "zip"])));
        RejectUsage("cli bad filename style rejected", () => BuildCommandOptions.FromInvocation(
            CliArguments.Parse(["build", "--source", "X", "--filename-style", "Fancy"])));

        // --- Project defaults precedence (parse level) ---------------------
        var fromProject = BuildCommandOptions.FromInvocation(CliArguments.Parse(["build", "--source", "X"]))
            .WithProjectDefaults("Project Name", "NameOnly");
        check("cli project supplies defaults", fromProject.Name == "Project Name" && fromProject.Style == PackageNamingStyle.NameOnly);
        var flagsWin = BuildCommandOptions.FromInvocation(CliArguments.Parse(
                ["build", "--source", "X", "--name", "Flag Name", "--filename-style", "Name-Setup-Version"]))
            .WithProjectDefaults("Project Name", "NameOnly");
        check("cli flags override project", flagsWin.Name == "Flag Name" && flagsWin.Style == PackageNamingStyle.NameSetupVersion);
        var badProjectStyle = BuildCommandOptions.FromInvocation(CliArguments.Parse(["build", "--source", "X"]))
            .WithProjectDefaults(null, "NotAStyle");
        check("cli invalid stored style ignored", badProjectStyle.Style == PackageNamingStyle.NameVersionSetup && badProjectStyle.Name == null);
        var imageDefaults = BuildCommandOptions.FromInvocation(CliArguments.Parse(["build", "--source", "X"]))
            .WithProjectDefaults(null, null, "C:\\Proj\\icon.ico", "C:\\Proj\\side.bmp");
        check("cli project supplies image defaults", imageDefaults.Icon == "C:\\Proj\\icon.ico" && imageDefaults.Sidebar == "C:\\Proj\\side.bmp");
        var imageFlagsWin = BuildCommandOptions.FromInvocation(CliArguments.Parse(
                ["build", "--source", "X", "--icon", "F.ico", "--sidebar", "S.bmp"]))
            .WithProjectDefaults(null, null, "C:\\Proj\\icon.ico", "C:\\Proj\\side.bmp");
        check("cli image flags override project", imageFlagsWin.Icon == "F.ico" && imageFlagsWin.Sidebar == "S.bmp");

        // --- Router against a scaffolded fixture project -------------------
        var environment = new CliEnvironment(evidence, Path.Combine(evidence, "cli-state"), "test");
        var fixture = Path.Combine(evidence, "cli-project");
        ProjectScaffolder.CreateBlank(fixture, "Cli Fixture");

        var inspectionBefore = TreeState(fixture);
        var adapterReport = PafCompatibilityAdapter.Inspect(fixture);
        check("PAF adapter exposes a versioned static contract and pinned tools", adapterReport.ContractVersion == PafCompatibilityAdapter.CurrentContractVersion
            && adapterReport.AssessmentScope == PafCompatibilityAdapter.StaticAssessmentScope
            && adapterReport.Toolchain.PafSpecVersion == PafLayout.DefaultPafSpecVersion
            && adapterReport.Toolchain.InstallerVersion == PafLayout.PinnedPortableAppsInstallerVersion
            && adapterReport.Toolchain.LauncherVersion == PafLayout.PinnedPortableAppsLauncherVersion
            && adapterReport.RuntimeQualification == PafCompatibilityAdapter.RuntimeQualificationNotAssessed
            && adapterReport.Status != PafCompatibilityAdapter.StatusBlocked);
        var pafInspect = await CommandRouter.ExecuteAsync(CliArguments.Parse(["paf", "inspect", fixture, "--json"]), environment, CancellationToken.None);
        check("paf inspect returns the same versioned static contract without writes", pafInspect.ExitCode == 0
            && pafInspect.Data!["contractVersion"]!.GetValue<int>() == 1
            && pafInspect.Data["assessmentScope"]!.GetValue<string>() == "static-only"
            && pafInspect.Data["status"]!.GetValue<string>() == adapterReport.Status
            && pafInspect.Data["runtimeQualification"]!.GetValue<string>() == "not-assessed"
            && pafInspect.Data["toolchain"]!["pafSpecVersion"]!.GetValue<string>() == PafLayout.DefaultPafSpecVersion
            && pafInspect.Data["toolchain"]!["installerVersion"]!.GetValue<string>() == PafLayout.PinnedPortableAppsInstallerVersion
            && pafInspect.Data["toolchain"]!["launcherVersion"]!.GetValue<string>() == PafLayout.PinnedPortableAppsLauncherVersion
            && TreeState(fixture) == inspectionBefore);
        var repeatedPafInspect = await CommandRouter.ExecuteAsync(CliArguments.Parse(["paf", "inspect", fixture, "--json"]), environment, CancellationToken.None);
        check("paf inspection JSON is deterministic for unchanged inputs", pafInspect.ToJson() == repeatedPafInspect.ToJson());

        var pluginRoot = Path.Combine(evidence, "paf-plugin-inspection");
        Directory.CreateDirectory(Path.Combine(pluginRoot, "App", "AppInfo"));
        File.WriteAllText(Path.Combine(pluginRoot, PafLayout.PluginInstallerIniPath.Replace('/', Path.DirectorySeparatorChar)), """
            [Format]
            Type=PortableApps.comFormat
            Version=4.0
            [Details]
            Name=Plugin Fixture
            PluginName=Plugin Fixture
            AppID=PluginFixturePlugin
            Publisher=AppWrap tests
            Category=Utilities
            Description=Inert plugin fixture
            Homepage=https://example.invalid/
            [Version]
            PackageVersion=1.0.0.0
            DisplayVersion=1.0
            """);
        var pluginBefore = TreeState(pluginRoot);
        var pluginReport = PafCompatibilityAdapter.Inspect(pluginRoot);
        check("plugin metadata inference finds its PAF version without saving a project", !pluginReport.ProjectFilePresent
            && pluginReport.ProjectName == "Plugin Fixture" && pluginReport.TargetPafSpecVersion == "4.0"
            && pluginReport.Diagnostics.Any(d => d.Code == "SpecVersionMismatch" && d.Severity == PafDiagnosticSeverity.Warning)
            && !File.Exists(ProjectStore.PathFor(pluginRoot)) && TreeState(pluginRoot) == pluginBefore);

        var mismatchedRoot = Path.Combine(evidence, "paf-version-review");
        ProjectScaffolder.CreateBlank(mismatchedRoot, "Future Spec Fixture", "4.0");
        var mismatchedReport = PafCompatibilityAdapter.Inspect(mismatchedRoot);
        check("PAF adapter marks out-of-pin project targets for review", mismatchedReport.Status == PafCompatibilityAdapter.StatusReviewRequired
            && mismatchedReport.Diagnostics.Any(d => d.Code == "SpecVersionMismatch" && d.Severity == PafDiagnosticSeverity.Warning));

        var validate = await CommandRouter.ExecuteAsync(CliArguments.Parse(["project", "validate", fixture, "--json"]), environment, CancellationToken.None);
        check("cli validate clean scaffold", validate.ExitCode == 0 && validate.Ok);
        using (var document = JsonDocument.Parse(validate.ToJson()))
        {
            var root = document.RootElement;
            check("cli json envelope shape", root.GetProperty("ok").GetBoolean()
                && root.GetProperty("command").GetString() == "project validate"
                && root.GetProperty("exitCode").GetInt32() == 0
                && root.GetProperty("error").ValueKind == JsonValueKind.Null
                && root.GetProperty("diagnostics").ValueKind == JsonValueKind.Array
                && root.GetProperty("result").GetProperty("root").GetString() == Path.GetFullPath(fixture)
                && root.GetProperty("result").GetProperty("projectFile").GetBoolean());
        }
        var info = await CommandRouter.ExecuteAsync(CliArguments.Parse(["project", "info", fixture]), environment, CancellationToken.None);
        check("cli project info", info.ExitCode == 0 && info.Data is not null
            && info.Data["name"]!.GetValue<string>() == "Cli Fixture"
            && info.Data["inferred"]!.GetValue<bool>() == false);

        // --- Config round-trip ----------------------------------------------
        var get = await CommandRouter.ExecuteAsync(CliArguments.Parse(["config", "get", fixture, "appinfo", "Details", "Name"]), environment, CancellationToken.None);
        check("cli config get", get.ExitCode == 0 && get.Data!["value"]!.GetValue<string>() == "Cli Fixture");
        var originalAppInfo = File.ReadAllBytes(Path.Combine(fixture, PafLayout.AppInfoPath));
        var set = await CommandRouter.ExecuteAsync(CliArguments.Parse(["config", "set", fixture, "appinfo", "Details", "Publisher", "CLI Test Publisher"]), environment, CancellationToken.None);
        check("cli config set", set.ExitCode == 0);
        var getAgain = await CommandRouter.ExecuteAsync(CliArguments.Parse(["config", "get", fixture, "appinfo", "Details", "Publisher"]), environment, CancellationToken.None);
        check("cli config round-trip", getAgain.Data!["value"]!.GetValue<string>() == "CLI Test Publisher");
        check("cli config persists canonical project draft and preserves linked source", ProjectConfigWorkspace.Open(ProjectSession.Open(fixture)).GetField(ProjectDocumentKind.AppInfo, "Details", "Publisher") == "CLI Test Publisher"
            && originalAppInfo.SequenceEqual(File.ReadAllBytes(Path.Combine(fixture, PafLayout.AppInfoPath))));
        var unknownDocument = await CommandRouter.ExecuteAsync(CliArguments.Parse(["config", "get", fixture, "bogus", "Details", "Name"]), environment, CancellationToken.None);
        check("cli config unknown document is usage", unknownDocument.ExitCode == 2);
        var unknownKey = await CommandRouter.ExecuteAsync(CliArguments.Parse(["config", "set", fixture, "appinfo", "Details", "NoSuchKey", "x"]), environment, CancellationToken.None);
        check("cli config unknown key is usage", unknownKey.ExitCode == 2 && (unknownKey.Error?.Contains("Name") ?? false));
        var badBoolean = await CommandRouter.ExecuteAsync(CliArguments.Parse(["config", "set", fixture, "appinfo", "License", "Shareable", "maybe"]), environment, CancellationToken.None);
        check("cli config boolean validated", badBoolean.ExitCode == 3);

        // --- Config: the project document's image properties ------------------
        var artDir = Path.Combine(fixture, "art");
        Directory.CreateDirectory(artDir);
        var iconFile = Path.Combine(artDir, "icon.png");
        File.WriteAllText(iconFile, "fixture png bytes");
        var listProject = await CommandRouter.ExecuteAsync(CliArguments.Parse(["config", "list", fixture, "project"]), environment, CancellationToken.None);
        check("cli config list project document", listProject.ExitCode == 0 && listProject.Data!["fields"] is System.Text.Json.Nodes.JsonArray { Count: 2 });
        var setIcon = await CommandRouter.ExecuteAsync(CliArguments.Parse(["config", "set", fixture, "project", "Images", "IconPath", iconFile]), environment, CancellationToken.None);
        check("cli config set project icon stores relative", setIcon.ExitCode == 0 && setIcon.Data!["value"]!.GetValue<string>() == "art/icon.png");
        var getIcon = await CommandRouter.ExecuteAsync(CliArguments.Parse(["config", "get", fixture, "project", "Images", "IconPath"]), environment, CancellationToken.None);
        check("cli config get project icon", getIcon.ExitCode == 0 && getIcon.Data!["value"]!.GetValue<string>() == "art/icon.png"
            && getIcon.Data!["resolved"]!.GetValue<string>() == Path.GetFullPath(iconFile));
        check("cli config project icon persisted", ProjectStore.Load(fixture)?.IconPath == "art/icon.png");
        var infoWithIcon = await CommandRouter.ExecuteAsync(CliArguments.Parse(["project", "info", fixture]), environment, CancellationToken.None);
        check("cli project info shows icon", infoWithIcon.ExitCode == 0
            && infoWithIcon.Data!["icon"]!["path"]!.GetValue<string>() == "art/icon.png"
            && infoWithIcon.Data["icon"]!["exists"]!.GetValue<bool>()
            && infoWithIcon.Data["sidebar"]!["path"] is null);
        var unknownImageKey = await CommandRouter.ExecuteAsync(CliArguments.Parse(["config", "set", fixture, "project", "Images", "BannerPath", "x.png"]), environment, CancellationToken.None);
        check("cli config unknown project key is usage", unknownImageKey.ExitCode == 2 && (unknownImageKey.Error?.Contains("iconPath") ?? false));

        // --- Profile validation ----------------------------------------------
        var goodProfile = Path.Combine(evidence, "good-profile.ini");
        File.WriteAllText(goodProfile, "[Launch]\r\nProgramExecutable=CliApp.exe\r\n");
        var profileOk = await CommandRouter.ExecuteAsync(CliArguments.Parse(["profile", "validate", goodProfile]), environment, CancellationToken.None);
        check("cli profile valid", profileOk.ExitCode == 0 && profileOk.Diagnostics.Count == 0);
        var badProfile = Path.Combine(evidence, "bad-profile.ini");
        File.WriteAllText(badProfile, "[Bogus]\r\nX=1\r\n");
        var profileBad = await CommandRouter.ExecuteAsync(CliArguments.Parse(["profile", "validate", badProfile]), environment, CancellationToken.None);
        check("cli profile invalid is validation failure", profileBad.ExitCode == 3 && profileBad.Diagnostics.Any(d => d.Code == "UnknownSection"));

        // --- Project previews and fail-closed dry-run dispatch -----------------
        var previewParent = Path.Combine(evidence, "plan-only-parent");
        var preview = Path.Combine(previewParent, "blank");
        var blankPlan = await CommandRouter.ExecuteAsync(
            CliArguments.Parse(["project", "create", preview, "--name", "Preview App", "--advanced", "--dry-run", "--json"]), environment, CancellationToken.None);
        check("cli blank template preview is read-only", blankPlan.ExitCode == 0 &&
            blankPlan.Data!["appId"]!.GetValue<string>() == "PreviewAppPortable" &&
            blankPlan.Data["advancedMode"]!.GetValue<bool>() &&
            blankPlan.Data["dryRun"]!.GetValue<bool>() && !Directory.Exists(previewParent));
        var blocked = await CommandRouter.ExecuteAsync(
            CliArguments.Parse(["project", "create", fixture, "--dry-run"]), environment, CancellationToken.None);
        check("cli blank template preview rejects a non-empty destination", blocked.ExitCode == 3);
        var wrapped = Path.Combine(evidence, "wrapped-preview");
        Directory.CreateDirectory(wrapped);
        var wrappedPlan = await CommandRouter.ExecuteAsync(
            CliArguments.Parse(["project", "create", wrapped, "--template", "wrapped", "--dry-run"]), environment, CancellationToken.None);
        check("cli wrapped template preview is read-only", wrappedPlan.ExitCode == 0 &&
            wrappedPlan.Data!["inferred"]!.GetValue<bool>() &&
            wrappedPlan.Data["dryRun"]!.GetValue<bool>() && !File.Exists(ProjectStore.PathFor(wrapped)));
        var refusedWrite = await CommandRouter.ExecuteAsync(
            CliArguments.Parse(["config", "set", fixture, "appinfo", "Details", "Publisher", "must not write", "--dry-run"]), environment, CancellationToken.None);
        check("cli dry-run cannot silently write a setting", refusedWrite.ExitCode == 2 &&
            ProjectConfigWorkspace.Open(ProjectSession.Open(fixture)).GetField(ProjectDocumentKind.AppInfo, "Details", "Publisher") == "CLI Test Publisher"
            && originalAppInfo.SequenceEqual(File.ReadAllBytes(Path.Combine(fixture, PafLayout.AppInfoPath))));
        var refusedAudit = await CommandRouter.ExecuteAsync(
            CliArguments.Parse(["audit", Path.Combine(evidence, "missing.exe"), "--runtime", "--dry-run"]), environment, CancellationToken.None);
        check("cli dry-run rejects runtime audit before dispatch", refusedAudit.ExitCode == 2);

        // --- Dry-run build writes nothing ------------------------------------
        var source = Path.Combine(evidence, "cli-source");
        Directory.CreateDirectory(source);
        File.Copy(Environment.ProcessPath!, Path.Combine(source, "CliApp.exe"));
        var outputFolder = Path.Combine(evidence, "cli-out");
        Directory.CreateDirectory(outputFolder);
        var outputFile = Path.Combine(outputFolder, "app.exe");
        var missingBackend = await CommandRouter.ExecuteAsync(
            CliArguments.Parse(["build", "--source", source, "--output", outputFile, "--dry-run"]), environment, CancellationToken.None);
        check("cli dry-run rejects missing compiler without writes", missingBackend.ExitCode == 3 && !File.Exists(outputFile));
        var completeEnvironment = environment with { BaseDirectory = backendRoot ?? Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "../../../../")) };
        var dryRun = await CommandRouter.ExecuteAsync(
            CliArguments.Parse(["build", "--source", source, "--output", outputFile, "--dry-run"]), completeEnvironment, CancellationToken.None);
        check("cli dry-run build validates", dryRun.ExitCode == 0 && dryRun.Data!["dryRun"]!.GetValue<bool>());
        check("cli dry-run writes nothing", !File.Exists(outputFile) && Directory.GetFiles(outputFolder).Length == 0);
        var dryBad = await CommandRouter.ExecuteAsync(
            CliArguments.Parse(["build", "--source", source, "--version", "1.x", "--output", outputFile, "--dry-run"]), completeEnvironment, CancellationToken.None);
        check("cli dry-run invalid input is validation failure", dryBad.ExitCode == 3 && !File.Exists(outputFile));

        var catalog = await CommandRouter.ExecuteAsync(CliArguments.Parse(["--help", "--json"]), environment, CancellationToken.None);
        check("cli JSON help lists every command", catalog.ExitCode == 0
            && catalog.Data!["commands"]!.AsArray().Count == CliArguments.Commands.Count
            && catalog.Data["usage"]!.AsArray().Count > 0);
        var commandHelp = await CommandRouter.ExecuteAsync(CliArguments.Parse(["build", "--help", "--json"]), environment, CancellationToken.None);
        var describedBuild = commandHelp.Data!["commands"]!.AsArray().Single()!;
        check("cli JSON command help lists the options", commandHelp.ExitCode == 0
            && describedBuild["name"]!.GetValue<string>() == "build"
            && describedBuild["supportsDryRun"]!.GetValue<bool>()
            && describedBuild["options"]!.AsArray().Any(option =>
                option!["name"]!.GetValue<string>() == "--source" && option["takesValue"]!.GetValue<bool>()));

        // --- Audit ------------------------------------------------------------
        check("cli parse audit command", CliArguments.Parse(["audit", "setup.msi"]).CommandKey == "audit");
        var auditSource = Path.Combine(evidence, "audit-source");
        Directory.CreateDirectory(auditSource);
        File.WriteAllBytes(Path.Combine(auditSource, "CliApp.exe"), [0x4D, 0x5A]);
        File.WriteAllText(Path.Combine(auditSource, "settings.ini"), "[app]\n");
        var auditZip = Path.Combine(evidence, "audit-sample.zip");
        System.IO.Compression.ZipFile.CreateFromDirectory(auditSource, auditZip);
        var draftPath = Path.Combine(evidence, "audit-draft.json");
        var audit = await CommandRouter.ExecuteAsync(
            CliArguments.Parse(["audit", auditZip, "--draft", draftPath, "--json"]), environment, CancellationToken.None);
        check("cli audit zip succeeds with draft", audit.ExitCode == 0 && File.Exists(draftPath)
            && audit.Data!["payloadFolder"] is not null && audit.Data["draftProfile"]!.GetValue<string>() == Path.GetFullPath(draftPath));
        var draftValidate = await CommandRouter.ExecuteAsync(CliArguments.Parse(["profile", "validate", draftPath]), environment, CancellationToken.None);
        check("cli audit draft validates as a profile", draftValidate.ExitCode == 0);
        var auditBad = await CommandRouter.ExecuteAsync(CliArguments.Parse(["audit", Path.Combine(evidence, "missing.zip")]), environment, CancellationToken.None);
        check("cli audit missing source is validation failure", auditBad.ExitCode == 3);
        await UpstreamPreviewChecks(evidence, completeEnvironment, check);
    }

    private static async Task UpstreamPreviewChecks(string evidence, CliEnvironment completeEnvironment, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "upstream-preview-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        var environment = completeEnvironment with { StateDirectory = Path.Combine(root, "state"), HostedInGui = true };
        async Task<CliResult> Preview(params string[] arguments) => await CommandRouter.ExecuteAsync(CliArguments.Parse(arguments), environment, CancellationToken.None);
        var nested = Path.Combine(root, "missing-parent", "new-project");
        var before = TreeState(root);
        (string Root, string Name, string AppId, string SpecVersion) apiPlan = ProjectScaffolder.PlanBlank(nested, " API Preview ", "3.8");
        check("public PlanBlank exact API plans nested parents without mutation", apiPlan == (Path.GetFullPath(nested), "API Preview", "APIPreviewPortable", "3.8") && TreeState(root) == before);
        bool invalidSpecRefused = false;
        try { _ = ProjectScaffolder.PlanBlank(nested, "API Preview", "3.8\ninvalid"); }
        catch (UserInputException) { invalidSpecRefused = true; }
        check("public PlanBlank retains PAF specification validation without mutation", invalidSpecRefused && TreeState(root) == before);
        var blank = await Preview("project", "create", nested, "--name", "Preview App", "--advanced", "--dry-run", "--json");
        check("blank preview returns complete identity without creating any tree", blank.ExitCode == 0 && blank.Data!["dryRun"]!.GetValue<bool>()
            && blank.Data["appId"]!.GetValue<string>() == "PreviewAppPortable" && blank.Data["advancedMode"]!.GetValue<bool>()
            && blank.Data["projectFile"]!.GetValue<string>() == ProjectStore.PathFor(nested) && blank.Data["pafSpecVersion"]!.GetValue<string>() == PafLayout.DefaultPafSpecVersion
            && TreeState(root) == before);
        var empty = Path.Combine(root, "empty"); Directory.CreateDirectory(empty); before = TreeState(root);
        var emptyPlan = await Preview("project", "create", empty, "--dry-run");
        check("blank preview preserves existing empty folder identity", emptyPlan.ExitCode == 0 && TreeState(root) == before);
        File.WriteAllText(Path.Combine(empty, "keep.txt"), "preserve destination"); before = TreeState(root);
        var nonempty = await Preview("project", "create", empty, "--dry-run");
        check("blank preview refuses nonempty destination without mutation", nonempty.ExitCode == 3 && TreeState(root) == before);
        var blocked = Path.Combine(root, "blocking-file"); File.WriteAllText(blocked, "ancestor is a file"); before = TreeState(root);
        var blockedPlan = await Preview("project", "create", Path.Combine(blocked, "nested", "project"), "--dry-run");
        check("blank preview refuses blocking ancestor without mutation", blockedPlan.ExitCode == 3 && TreeState(root) == before);
        var target = Path.Combine(root, "junction-target"); Directory.CreateDirectory(target);
        File.WriteAllText(Path.Combine(target, "marker.txt"), "owned target preserved");
        var link = Path.Combine(root, "linked-source");
        var linked = await ProcessRunner.RunAsync(Path.Combine(Environment.SystemDirectory, "cmd.exe"), ["/d", "/c", "mklink", "/J", link, target], root, CancellationToken.None, TimeSpan.FromSeconds(10));
        check("preview linked-path fixture is available", linked.ExitCode == 0);
        if (linked.ExitCode == 0)
        {
            try
            {
                before = TreeState(root);
                var linkedBlank = await Preview("project", "create", Path.Combine(link, "new-project"), "--dry-run");
                var linkedWrapped = await Preview("project", "create", link, "--template", "wrapped", "--dry-run");
                check("both project previews reject linked paths without traversing or mutating target", linkedBlank.ExitCode == 3 && linkedWrapped.ExitCode == 3 && TreeState(root) == before);
            }
            finally { Directory.Delete(link); }
        }
        var source = Path.Combine(root, "application"); Directory.CreateDirectory(source);
        File.Copy(Environment.ProcessPath!, Path.Combine(source, "App.exe")); before = TreeState(root);
        var wrapped = await Preview("project", "create", source, "--template", "wrapped", "--dry-run");
        check("wrapped inference preview returns canonical project location without saving", wrapped.ExitCode == 0 && wrapped.Data!["inferred"]!.GetValue<bool>()
            && wrapped.Data["projectFile"]!.GetValue<string>() == ProjectStore.PathFor(source) && wrapped.Data["dryRun"]!.GetValue<bool>() && TreeState(root) == before);
        var missing = await Preview("project", "create", Path.Combine(root, "absent-wrapped"), "--template", "wrapped", "--dry-run");
        check("wrapped preview rejects missing source without creating it", missing.ExitCode == 3 && TreeState(root) == before);
        var session = ProjectSession.Open(source);
        session.Project.Name = "Canonical saved identity";
        session.Project.UserChoices[ProjectScaffolder.TemplateChoiceKey] = "ExistingOrigin";
        session.Authoring.RawFields["UnknownFutureDraft"] = "invalid retained draft";
        session.Authoring.StandardSetup.ScriptText = "invalid inactive setup draft";
        session.AddDocument("saved", "Other/Source/notes.txt", "text", "exact saved draft");
        session.Save(); before = TreeState(root);
        var savedPlan = await Preview("project", "create", source, "--template", "wrapped", "--name", "Must not replace saved identity", "--dry-run");
        check("wrapped saved preview preserves entire saved project documents and source bytes", savedPlan.ExitCode == 0 && !savedPlan.Data!["inferred"]!.GetValue<bool>()
            && savedPlan.Data["name"]!.GetValue<string>() == "Canonical saved identity" && TreeState(root) == before);
        var actualBlankPath = Path.Combine(root, "real-blank");
        var actualBlank = await Preview("project", "create", actualBlankPath, "--name", "Actual Blank", "--advanced");
        check("real blank creation retains canonical authoring and result identity", actualBlank.ExitCode == 0 && !actualBlank.Data!["dryRun"]!.GetValue<bool>()
            && ProjectSession.Open(actualBlankPath).Authoring.Complexity == ComplexityMode.Advanced
            && actualBlank.Data["projectFile"]!.GetValue<string>() == ProjectStore.PathFor(actualBlankPath));
        var spacedPath = Path.Combine(root, "spaced-name-project"); before = TreeState(root);
        var spacedPreview = await Preview("project", "create", spacedPath, "--name", "  Spaced App  ", "--dry-run", "--json");
        check("blank CLI preview reports trimmed canonical name without mutation", spacedPreview.ExitCode == 0
            && spacedPreview.Data!["name"]!.GetValue<string>() == "Spaced App" && TreeState(root) == before);
        var spacedCreation = await Preview("project", "create", spacedPath, "--name", "  Spaced App  ", "--json");
        var spacedProject = ProjectStore.Load(spacedPath)!;
        check("blank CLI preview real result saved name and AppID agree for surrounding spaces", spacedCreation.ExitCode == 0
            && spacedCreation.Data!["name"]!.GetValue<string>() == spacedPreview.Data!["name"]!.GetValue<string>()
            && spacedProject.Name == spacedCreation.Data["name"]!.GetValue<string>()
            && spacedCreation.Data["appId"]!.GetValue<string>() == spacedPreview.Data["appId"]!.GetValue<string>()
            && spacedCreation.Data["appId"]!.GetValue<string>() == ProjectScaffolder.DeriveAppId(spacedProject.Name)
            && File.ReadAllText(Path.Combine(spacedPath, PafLayout.AppInfoPath)).Contains("AppID=" + spacedCreation.Data["appId"]!.GetValue<string>())
            && spacedCreation.Lines.Any(line => line.Contains("Created blank PAF project 'Spaced App'", StringComparison.Ordinal)));
        var actualWrapped = await Preview("project", "create", source, "--template", "wrapped");
        var reopened = ProjectSession.Open(source);
        check("real wrapped save preserves saved origin and inactive canonical drafts", actualWrapped.ExitCode == 0 && !actualWrapped.Data!["dryRun"]!.GetValue<bool>()
            && reopened.Project.UserChoices[ProjectScaffolder.TemplateChoiceKey] == "ExistingOrigin"
            && reopened.Authoring.RawFields["UnknownFutureDraft"] == "invalid retained draft" && reopened.Documents.Single(d => d.Id == "saved").Text == "exact saved draft");
        before = TreeState(root);
        var build = await Preview("build", "--source", source, "--output", Path.Combine(root, "planned.exe"), "--dry-run");
        // The saved inactive invalid ISS draft must not be silently accepted by the canonical build planner.
        check("build dry-run preserves canonical validation diagnostics without effects", build.ExitCode == 3 && build.Data!["dryRun"]!.GetValue<bool>() && TreeState(root) == before);
        var batchSource = Path.Combine(root, "batch-application"); Directory.CreateDirectory(batchSource);
        File.Copy(Environment.ProcessPath!, Path.Combine(batchSource, "App.exe"));
        var batchSession = ProjectSession.Open(batchSource); batchSession.Authoring.MainExecutable = "App.exe";
        batchSession.Authoring.OutputPaths[OutputMode.Standard] = Path.Combine(root, "batch-planned.exe"); batchSession.Save();
        before = TreeState(root);
        var validBuild = await Preview("build", "--source", batchSource, "--output", Path.Combine(root, "single-planned.exe"), "--dry-run", "--json");
        check("valid build dry-run performs shared complete preflight with no state or output writes", validBuild.ExitCode == 0 && validBuild.Data!["dryRun"]!.GetValue<bool>() && TreeState(root) == before);
        var manifest = Path.Combine(root, "batch.json");
        File.WriteAllText(manifest, JsonSerializer.Serialize(new { schemaVersion = 1, items = new[] { new { id = "one", projectFilePath = batchSession.ProjectFilePath } } }));
        before = TreeState(root);
        var batch = await Preview("batch", manifest, "--dry-run", "--json");
        check("batch remains an allowed complete read-only preflight", batch.ExitCode == 0 && batch.Data!["dryRun"]!.GetValue<bool>() && TreeState(root) == before);
        var dispatches = 0;
        var tripwire = environment with { OnCommandDispatch = _ => { dispatches++; throw new InvalidOperationException("A refused preview reached the dispatch boundary."); } };
        var requestByCommand = new Dictionary<string, string[]>
        {
            ["recipe build"] = ["recipe", "build", Path.Combine(root, "missing-recipe.json"), "--sha256", new string('0', 64), "--output", Path.Combine(root, "recipe-output.exe")],
            ["recovery inspect"] = ["recovery", "inspect", Path.Combine(root, "missing-recovery.json")],
            ["paf inspect"] = ["paf", "inspect", Path.Combine(root, "missing-paf-folder")],
            ["project validate"] = ["project", "validate", source], ["project info"] = ["project", "info", source],
            ["project export-sources"] = ["project", "export-sources", source, "--output", Path.Combine(root, "export")],
            ["config list"] = ["config", "list", source], ["config get"] = ["config", "get", source, "appinfo", "Details", "Name"],
            ["config set"] = ["config", "set", source, "appinfo", "Details", "Publisher", "must not write"],
            ["profile validate"] = ["profile", "validate", Path.Combine(root, "missing-profile.ini")],
            ["test"] = ["test", source], ["audit"] = ["audit", Path.Combine(root, "missing-installer.exe"), "--draft", Path.Combine(root, "audit-draft.json")], ["gui"] = ["gui"]
        };
        check("dry-run policy is the exact implemented public allowlist", CliArguments.Commands.Keys.Where(CliArguments.SupportsDryRun).ToHashSet().SetEquals(new[] { "build", "batch", "project create", "portabilize" }));
        check("closed preview regression matrix covers every unsupported command", requestByCommand.Keys.ToHashSet().SetEquals(CliArguments.Commands.Keys.Where(k => !CliArguments.SupportsDryRun(k))));
        before = TreeState(root);
        var wholeCatalog = await CommandRouter.ExecuteAsync(CliArguments.Parse(["--help", "--json", "--dry-run"]), tripwire, CancellationToken.None);
        check("top-level JSON help preserves the complete current command catalog without dispatch", wholeCatalog.ExitCode == 0 && dispatches == 0
            && wholeCatalog.Data!["commands"]!.AsArray().Select(c => c!["name"]!.GetValue<string>()).ToHashSet().SetEquals(CliArguments.Commands.Keys) && TreeState(root) == before);
        foreach (var pair in requestByCommand)
        {
            var result = await CommandRouter.ExecuteAsync(CliArguments.Parse([.. pair.Value, "--dry-run", "--json"]), tripwire, CancellationToken.None);
            check("unsupported preview refuses before dispatch or any mutation: " + pair.Key, result.ExitCode == 2 && dispatches == 0 && TreeState(root) == before);
        }
        foreach (var key in CliArguments.Commands.Keys)
        {
            var help = await CommandRouter.ExecuteAsync(CliArguments.Parse([.. key.Split(' '), "--help", "--json", "--dry-run"]), tripwire, CancellationToken.None);
            var command = help.Data!["commands"]!.AsArray().Single()!;
            check("structured help preserves catalog options and precise preview capability: " + key, help.ExitCode == 0 && dispatches == 0
                && command["name"]!.GetValue<string>() == key && command["supportsDryRun"]!.GetValue<bool>() == CliArguments.SupportsDryRun(key)
                && command["options"]!.AsArray().Select(o => o!["name"]!.GetValue<string>()).SequenceEqual(CliArguments.Commands[key].Options.Select(o => "--" + o.Name))
                && command["options"]!.AsArray().Select(o => o!["takesValue"]!.GetValue<bool>()).SequenceEqual(CliArguments.Commands[key].Options.Select(o => o.TakesValue))
                && command["options"]!.AsArray().Select(o => o!["description"]!.GetValue<string>()).SequenceEqual(CliArguments.Commands[key].Options.Select(o => o.Description)) && TreeState(root) == before);
        }
        var version = await CommandRouter.ExecuteAsync(CliArguments.Parse(["--version", "--dry-run"]), tripwire, CancellationToken.None);
        check("version metadata precedes preview dispatch gate", version.ExitCode == 0 && dispatches == 0 && TreeState(root) == before);
    }

    private static string TreeState(string root)
    {
        var entries = new List<string>(); var count = 0; long bytes = 0;
        void Walk(string directory, int depth)
        {
            if (depth > 40) throw new InvalidOperationException("Owned preview fixture exceeds depth limit.");
            foreach (var path in Directory.EnumerateFileSystemEntries(directory).Order(StringComparer.Ordinal))
            {
                if (++count > 5000) throw new InvalidOperationException("Owned preview fixture exceeds entry limit.");
                var attributes = File.GetAttributes(path); var relative = Path.GetRelativePath(root, path);
                if ((attributes & FileAttributes.ReparsePoint) != 0) { entries.Add("link:" + relative); continue; }
                if ((attributes & FileAttributes.Directory) != 0) { entries.Add("directory:" + relative + ":" + Directory.GetLastWriteTimeUtc(path).Ticks); Walk(path, depth + 1); }
                else
                {
                    var info = new FileInfo(path); bytes += info.Length;
                    if (bytes > 64 * 1024 * 1024) throw new InvalidOperationException("Owned preview fixture exceeds byte limit.");
                    entries.Add("file:" + relative + ":" + info.LastWriteTimeUtc.Ticks + ":" + info.Length + ":" + Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(File.ReadAllBytes(path))));
                }
            }
        }
        Walk(root, 0); return string.Join("\n", entries);
    }
}
