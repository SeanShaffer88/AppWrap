using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Projects;
using AppWrap.Core.PortableProfiles;
using AppWrap.Generators;
using AppWrap.Core.Wizard;
using Microsoft.Win32;

namespace AppWrap.Gui;
public partial class MainWindow
{
    private string idePage = "Home";
    private BuildPlanResult? reviewedPlan;
    private CancellationTokenSource? planningCancellation;
    private IReadOnlyList<BuildResult> lastBuildResults = [];
    private Button? planExecuteButton;
    private TextBlock? planStateLabel;
    private void InvalidateReviewedPlan()
    {
        reviewedPlan = null;
        if (planExecuteButton != null) planExecuteButton.IsEnabled = false;
        if (planStateLabel != null) planStateLabel.Text = "Project Changed · Validate The Complete Plan Again";
    }
    private int diagnosticPage;
    private string sourcePreview = "";
    private readonly List<string> activity = [];
    private Task activityLogTail = Task.CompletedTask;
    private readonly string activityLogName = DateTimeOffset.UtcNow.ToString("yyyyMMddTHHmmss" ) + "-" + Guid.NewGuid().ToString("N") + ".jsonl";
    private string? activityLoggingIssue;
    private static readonly string[] IdePages = ["Home", "Guided", "Project", "Branding", "Standard Setup", "Portable Profile", "Documents", "Build Plan", "Activity"];
    private void AddActivity(string phase, string detail)
    {
        // Ordinary timeline contains no raw source, secrets or private absolute paths.
        activity.Add(DateTime.Now.ToString("HH:mm:ss") + " · " + phase + " · " + Path.GetFileName(detail));
        if (activity.Count > 1000) activity.RemoveAt(0);
        var prior = activityLogTail;
        var entry = JsonSerializer.Serialize(new { schemaVersion = 1, at = DateTimeOffset.UtcNow, phase,
            detailSha256 = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(detail))) });
        activityLogTail = Task.Run(async () =>
        {
            try { await prior.ConfigureAwait(false); } catch (Exception) { }
            try
            {
                var folder = Path.Combine(StateDirectory, "Activity"); InputRules.SafePath(folder); Directory.CreateDirectory(folder);
                await File.AppendAllTextAsync(Path.Combine(folder, activityLogName), entry + "\n").ConfigureAwait(false);
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException or UserInputException)
            { activityLoggingIssue = "Local activity log incomplete: " + error.Message; }
        });
    }
    private bool taskDeskRefreshingToolbar;
    private void RefreshProjectToolbar()
    {
        if (ProjectStatus == null) return;
        ProjectStatus.Text = projectSession == null ? "No Project Open" : name + " · Project Draft";
        taskDeskRefreshingToolbar = true;
        try
        {
        ProjectNavigator.ItemsSource = Authoring.Complexity == ComplexityMode.Advanced ? IdePages : new[] { "Home", "Guided", "Branding", "Build Plan", "Activity" };
        if (!ProjectNavigator.Items.Contains(idePage)) idePage = showingHome ? "Home" : "Guided";
        ProjectNavigator.SelectedItem = idePage;
        }
        finally { taskDeskRefreshingToolbar = false; }
    }
    private void ProjectOpenClick(object sender, RoutedEventArgs e) => OpenProjectFile();
    private async void ProjectSaveClick(object sender, RoutedEventArgs e) { if (scanning || busy || testBusy || auditBusy) return; await SaveCurrentProjectAsync(false); Render(); if (closingAfterCancel) Close(); }
    private async void ProjectSaveAsClick(object sender, RoutedEventArgs e) { if (scanning || busy || testBusy || auditBusy) return; await SaveCurrentProjectAsync(true); Render(); if (closingAfterCancel) Close(); }
    private void ComplexityChanged(object sender, SelectionChangedEventArgs e)
    { if (restoringSession || Page == null) return; Authoring.Complexity = ComplexityPicker.SelectedIndex == 1 ? ComplexityMode.Advanced : ComplexityMode.Standard; InvalidateReviewedPlan(); Render(); }
    private void ProjectNavigationChanged(object sender, SelectionChangedEventArgs e)
    { if (taskDeskRefreshingToolbar || Page == null || NavigationBusy || ProjectNavigator.SelectedItem is not string selected || selected == idePage && taskDeskUtility == null) return; if (selected == "Home") { HomeClick(sender, e); return; } if (selected == "Guided" && projectSession == null && pendingWorkflowIntent == null) { SelectWorkflowIntent(WorkflowIntent.Setup, true); return; } CommitProfileViews(); taskDeskUtility = null; showingHome = false; idePage = selected; Render(); }
    private void RenderIdePage(StackPanel panel)
    {
        NextButton.Visibility = BackButton.Visibility = Visibility.Collapsed; Question.Text = idePage; Hint.Text = "One Project · Offline Tools · Standard And Advanced Share Every Draft";
        if (projectSession == null && idePage != "Activity") { panel.Children.Add(Label("Choose an application folder in Guided, or open a saved project.")); return; }
        switch (idePage)
        {
            case "Project": RenderProjectSettings(panel); break;
            case "Branding": RenderBranding(panel); break;
            case "Standard Setup": RenderStandardExpert(panel); break;
            case "Portable Profile": RenderPortableBehavior(panel); break;
            case "Documents": OpenProjectConfigView(panel); break;
            case "Build Plan": RenderBuildPlan(panel); break;
            default: panel.Children.Add(new PagedTextEditor(() => (activityLoggingIssue ?? "Redacted Local Activity Log · " + Path.Combine(StateDirectory, "Activity", activityLogName)) + "\n" + string.Join("\n", activity))); break;
        }
    }
    private void TextField(StackPanel panel, string label, string value, Action<string> update, bool readOnly = false, string? draftKey = null)
    {
        var key = draftKey ?? label; panel.Children.Add(Label(label)); var box = new TextBox { Text = Authoring.RawFields.TryGetValue(key, out var draft) ? draft : value, FontSize = 18, MinHeight = 40, IsReadOnly = readOnly }; box.TextChanged += (_, _) => { try { update(box.Text); InvalidateReviewedPlan(); Authoring.RawFields.Remove(key); Authoring.RawFields.Remove("Invalid:" + key); } catch (Exception error) { Authoring.RawFields[key] = box.Text; Authoring.RawFields["Invalid:" + key] = error.Message; ShowError(error); } }; panel.Children.Add(box);
    }
    private void Choice<T>(StackPanel panel, string label, T value, Action<T> update) where T : struct, Enum
    {
        panel.Children.Add(Label(label)); var choice = new ComboBox { ItemsSource = Enum.GetValues<T>(), SelectedItem = value, FontSize = 18, MinHeight = 40 };
        choice.SelectionChanged += (_, _) => { if (choice.SelectedItem is T selected) { update(selected); InvalidateReviewedPlan(); } }; panel.Children.Add(choice);
    }
    private int projectSettingsPage;
    private int UiRowsPerPage => ActualHeight < 850 ? 1 : ActualHeight < 1000 ? 2 : 3;
    private void RenderProjectSettings(StackPanel panel)
    {
        var section = new ComboBox { ItemsSource = new[] { "Source Layout And Launch", "Scratch And Local Policy", "Output Targets" }, SelectedIndex = projectSettingsPage };
        section.SelectionChanged += (_, _) => { projectSettingsPage = section.SelectedIndex; Render(); }; panel.Children.Add(section);
        if (projectSettingsPage == 2)
        {
            panel.Children.Add(Label("Active outputs: " + WorkflowStart.Summary(Authoring)));
            foreach (var target in Enum.GetValues<OutputMode>())
            {
                var option = new CheckBox { Content = WorkflowStart.TargetLabel(target), IsChecked = ActiveTargets.Contains(target), FontSize = 18, Margin = new(0, 8, 0, 8) };
                option.Checked += (_, _) => { CommitProfileViews(); if (!Authoring.Targets.Contains(target)) Authoring.Targets.Add(target); InvalidateReviewedPlan(); RestoreOutputForTarget(); Render(); };
                option.Unchecked += (_, _) => { CommitProfileViews(); Authoring.Targets.RemoveAll(t => t == target); InvalidateReviewedPlan(); RestoreOutputForTarget(); Render(); }; panel.Children.Add(option);
            }
            panel.Children.Add(Label("Every selected output remains active. Inactive paths and source drafts stay in the complete project. Build Plan validates the actual combination.")); return;
        }
        if (projectSettingsPage == 0)
        {
        Choice(panel, "Source Layout", Authoring.SourceKind, v => Authoring.SourceKind = v);
        Choice(panel, "Launch Choice", Authoring.LaunchKind, SetLaunchKind);
        Choice(panel, "Portable Package Kind", Authoring.PackageKind, v => Authoring.PackageKind = v);
        panel.Children.Add(Label(Authoring.LaunchKind == ProjectLaunchKind.Application ? "Application: select a source executable in Guided." : "Destination Preflight Only: This component has no selected process target. Close its receiving application before installation; no process quiescence is claimed."));
        return;
        }
        TextField(panel, "Optional Scratch Folder (Existing Local Or RAM Volume)", Authoring.ScratchRoot ?? "", v => Authoring.ScratchRoot = string.IsNullOrWhiteSpace(v) ? null : v);
        TextField(panel, "Optional Local Organization Policy", Authoring.PolicyPath ?? "", v => Authoring.PolicyPath = string.IsNullOrWhiteSpace(v) ? null : v);
        panel.Children.Add(Label("Scratch uses a private per-build folder. No driver, elevation, cloud account or certificate is required. Build Plan checks boundaries and lists recovery paths."));
    }
    private void SetLaunchKind(ProjectLaunchKind value)
    {
        if (value == Authoring.LaunchKind) return;
        if (value != ProjectLaunchKind.Application && Authoring.LaunchKind == ProjectLaunchKind.Application)
        {
            Authoring.RawFields["InactiveApplication.StandardOptions"] = JsonSerializer.Serialize(Authoring.StandardOptions);
            Authoring.RawFields["InactiveApplication.StartMenu"] = startMenu.ToString(); Authoring.RawFields["InactiveApplication.Desktop"] = desktop.ToString();
            Authoring.StandardOptions = new(false); startMenu = desktop = false;
        }
        else if (value == ProjectLaunchKind.Application)
        {
            Authoring.StandardOptions = Authoring.RawFields.TryGetValue("InactiveApplication.StandardOptions", out var options) ? JsonSerializer.Deserialize<StandardInstallerOptions>(options) ?? new() : new();
            startMenu = !Authoring.RawFields.TryGetValue("InactiveApplication.StartMenu", out var menu) || bool.TryParse(menu, out var menuValue) && menuValue;
            desktop = Authoring.RawFields.TryGetValue("InactiveApplication.Desktop", out var desk) && bool.TryParse(desk, out var deskValue) && deskValue;
        }
        Authoring.LaunchKind = value; InvalidateReviewedPlan(); Render();
    }
    private void RenderStandardExpert(StackPanel panel)
    {
        panel.Children.Add(Label("Canonical ISS Draft · Preserves Unknown Sections · Used Only By Standard Installer Targets"));
        panel.Children.Add(new PagedTextEditor(() => Authoring.StandardSetup.ScriptText, text => { projectSession?.RevokeRuntimeApprovals(); InvalidateReviewedPlan(); Authoring.StandardSetup.ScriptText = text; }));
        var setupActions = new WrapPanel();
        var review = SmallButton("Review Updated Source…", "StandardReview");
        review.Click += async (_, _) =>
        {
            try { Scanning(true); var document = await Task.Run(() => StandardSetupSourcePolicy.ReviewDocument(Authoring.StandardSetup)); Scanning(false); ReviewSource(document, "standard-setup"); }
            catch (Exception error) { Scanning(false); ShowError(error); }
        }; setupActions.Children.Add(review);
        var code = SmallButton("Runtime Pascal…", "StandardRuntimePascal");
        code.Click += (_, _) => ShowDocumentDialog("Runtime Pascal", () => Authoring.StandardSetup.RuntimePascal, text => { projectSession?.RevokeRuntimeApprovals(); InvalidateReviewedPlan(); Authoring.StandardSetup.RuntimePascal = text; }); setupActions.Children.Add(code); panel.Children.Add(setupActions);
        panel.Children.Add(Label("Review applies to exact current source. Unsupported compiler actions remain export-only; plan diagnostics show each effect."));
    }
    private static void StyleOwnedWindow(Window window) { window.SetResourceReference(Window.BackgroundProperty, "Canvas"); window.SetResourceReference(Window.ForegroundProperty, "Text"); }
    private void ShowDocumentDialog(string title, Func<string> read, Action<string>? write, int startLine = 1)
    {
        // Central enforcement covers diagnostics as well as normal document routes.
        // A caller providing a callback cannot silently grant Standard raw editing.
        var advanced = Authoring.Complexity == ComplexityMode.Advanced;
        var effectiveWrite = advanced ? write : null;
        var window = new Window { Owner = this, Title = title, Width = Math.Min(1000, SystemParameters.WorkArea.Width), Height = Math.Min(540, SystemParameters.WorkArea.Height), WindowStartupLocation = WindowStartupLocation.CenterOwner,
            Background = Background, Foreground = Foreground, FontSize = 18, ResizeMode = ResizeMode.NoResize };
        var content = new StackPanel { Margin = new(20) };
        if (write != null && !advanced)
        {
            content.Children.Add(Label("Standard Mode · Exact Source Is Read Only"));
            var edit = SmallButton("Switch To Advanced And Edit…", "DiagnosticEditAdvanced");
            edit.Click += (_, _) =>
            {
                Authoring.Complexity = ComplexityMode.Advanced;
                ComplexityPicker.SelectedIndex = 1;
                InvalidateReviewedPlan();
                window.Close();
                ShowDocumentDialog(title, read, write, startLine);
            };
            content.Children.Add(edit);
        }
        content.Children.Add(new PagedTextEditor(read, effectiveWrite, startLine));
        var done = SmallButton("Done — Draft Kept", "DocumentDone"); done.Click += (_, _) => window.Close(); content.Children.Add(done); window.Content = content; StyleOwnedWindow(window); window.ShowDialog();
    }
    private void ReviewSource(ProjectDocumentDraft document, string purpose)
    {
        if (projectSession == null) return;
        var review = new Window { Owner = this, Title = "Review Updated Source", Width = Math.Min(1050, SystemParameters.WorkArea.Width), Height = Math.Min(600, SystemParameters.WorkArea.Height), ResizeMode = ResizeMode.NoResize, WindowStartupLocation = WindowStartupLocation.CenterOwner, Background = Background, Foreground = Foreground, FontSize = 18 };
        var panel = new StackPanel { Margin = new(20) }; panel.Children.Add(Label(document.RelativePath + " · Review Applies Only To These Exact Bytes"));
        panel.Children.Add(new PagedTextEditor(() => document.Text));
        panel.Children.Add(Label(purpose == "ForceCleanup" ? "Force cleanup deletes the listed keys and folders, including nonempty locations. Review every affected path; this acknowledgement applies only to this exact current profile." : "Supported runtime-source subset only. Compile-time execution, network and uncaptured host reads cannot be authorized here. Edits require fresh review."));
        var approve = SmallButton("Approve Exact Source For This Session", "ReviewApprove"); approve.Click += (_, _) => { projectSession.ApproveDocumentReview(document, purpose); InvalidateReviewedPlan(); AddActivity("Source Reviewed", document.RelativePath); review.DialogResult = true; };
        var cancel = SmallButton("Keep Editing", "ReviewCancel"); cancel.Click += (_, _) => review.Close(); var bar = new WrapPanel(); bar.Children.Add(approve); bar.Children.Add(cancel); panel.Children.Add(bar); review.Content = panel; StyleOwnedWindow(review); review.ShowDialog();
    }
    private async Task ReviewPlanAsync()
    {
        if (projectSession == null) throw new UserInputException("Choose a source folder first.");
        RequirePortableReadiness();
        RequirePortableConfiguration();
        if (ActiveTargets.Any(t => Authoring.RawFields.ContainsKey("Workflow.OutputDraft." + t))) throw new UserInputException("Apply each preserved exact output-path draft before reviewing the build plan.");
        CommitProfileViews(); CommitOutputChoices();
        if (Authoring.RawFields.Any(p => p.Key.StartsWith("Invalid:", StringComparison.Ordinal) && (!p.Key.StartsWith("Invalid:OutputLocation:", StringComparison.Ordinal) || p.Key == InvalidOutputDraftKey) && (UsesPortable || !p.Key.StartsWith("Invalid:Profile:", StringComparison.Ordinal)))) throw new UserInputException("Correct the preserved invalid field drafts before validating a build plan.");
        planningCancellation = new(); Scanning(true);
        try
        {
            reviewedPlan = await Task.Run(() => new BuildPlanningService(AppContext.BaseDirectory, StateDirectory).CreatePlanAsync(projectSession.CreateSnapshot(), planningCancellation!.Token));
            diagnosticPage = 0; idePage = "Build Plan"; AddActivity("Plan Reviewed", reviewedPlan.CanBuild ? "Configuration Validated" : "Review Required"); Render();
        }
        finally { Scanning(false); planningCancellation?.Dispose(); planningCancellation = null; if (closingAfterCancel) Close(); }
    }
    private void RenderBuildPlan(StackPanel panel)
    {
        var bar = new WrapPanel(); var refresh = SmallButton("Validate Complete Plan", "PlanValidate"); refresh.Click += async (_, _) => { try { await ReviewPlanAsync(); } catch (Exception error) { ShowError(error); } }; bar.Children.Add(refresh);
        var build = SmallButton("Build Reviewed Plan", "PlanExecute"); planExecuteButton = build; build.IsEnabled = reviewedPlan?.CanBuild == true && !busy; build.Click += async (_, _) => { try { await ExecuteReviewedPlanAsync(); } catch (Exception error) { ShowError(error); } }; bar.Children.Add(build);
        var preview = SmallButton("Generated Source…", "PlanSourcePreview"); preview.Click += (_, _) => PreviewPlanSource(); bar.Children.Add(preview); panel.Children.Add(bar);
        if (reviewedPlan == null) { panel.Children.Add(Label("Not Validated. This runs the same complete preflight used by actual GUI and CLI builds.")); return; }
        planStateLabel = Label(reviewedPlan.CanBuild ? "Configuration Validated · Not Compiled Or Executed" : "Review Required · Build Refused Until Errors Are Resolved"); panel.Children.Add(planStateLabel);
        var diagnostics = reviewedPlan.Diagnostics;
        foreach (var diagnostic in diagnostics.Skip(diagnosticPage * UiRowsPerPage).Take(UiRowsPerPage))
        {
            var caption = $"{diagnostic.Severity} · {diagnostic.Effect?.ToString() ?? "Used"} · {diagnostic.Code}\n{diagnostic.Message}";
            var line = new Button { Content = new TextBlock { Text = caption.Length > 260 ? caption[..260] + "…" : caption, TextWrapping = TextWrapping.Wrap, MaxHeight = 66, TextTrimming = TextTrimming.CharacterEllipsis }, ToolTip = diagnostic.Code, FontSize = 16, HorizontalContentAlignment = HorizontalAlignment.Left, Margin = new(0, 2, 0, 2) };
            line.Click += (_, _) => OpenDiagnostic(diagnostic); panel.Children.Add(line);
        }
        var pager = new WrapPanel(); var previous = SmallButton("Previous Diagnostics", "DiagPrevious"); previous.Click += (_, _) => { diagnosticPage = Math.Max(0, diagnosticPage - 1); Render(); }; var next = SmallButton("Next Diagnostics", "DiagNext"); next.Click += (_, _) => { diagnosticPage = Math.Min(Math.Max(0, (diagnostics.Count - 1) / UiRowsPerPage), diagnosticPage + 1); Render(); }; pager.Children.Add(previous); pager.Children.Add(next); panel.Children.Add(pager);
        if (reviewedPlan.Plan is { } plan) { var receipt = SmallButton("View Plan Receipt…", "PlanReceipt"); receipt.Click += (_, _) => ShowDocumentDialog("Reviewed Plan Receipt", () => "Plan " + plan.PlanHash + "\nScratch: " + plan.ScratchRoot + "\n" + string.Join("\n", plan.Outputs.Select(o => (o.Exists ? "Replace After Review: " : "Create: ") + o.Path)), null); panel.Children.Add(receipt); }
    }
    private void OpenDiagnostic(BuildDiagnostic diagnostic)
    {
        var document = projectSession?.Documents.FirstOrDefault(d => d.RelativePath.Equals(diagnostic.Path, StringComparison.OrdinalIgnoreCase));
        if (document == null && diagnostic.Path?.EndsWith(".iss", StringComparison.OrdinalIgnoreCase) == true) { ShowDocumentDialog("Standard Setup · Line " + (diagnostic.Line ?? 1), () => Authoring.StandardSetup.ScriptText, text => { projectSession?.RevokeRuntimeApprovals(); InvalidateReviewedPlan(); Authoring.StandardSetup.ScriptText = text; }, diagnostic.Line ?? 1); return; }
        if (document == null) { Error.Text = diagnostic.Message + (diagnostic.Hint == null ? "" : " " + diagnostic.Hint); return; }
        ShowDocumentDialog(document.RelativePath + " · Line " + (diagnostic.Line ?? 1), () => document.Text, text => { document.Text = text; InvalidateReviewedPlan(); }, diagnostic.Line ?? 1);
    }
    private async void PreviewPlanSource()
    {
        try
        {
            if (reviewedPlan?.Plan is not { } plan) throw new UserInputException("Validate a complete plan first.");
            Scanning(true);
            sourcePreview = await Task.Run(() =>
            {
                var input = plan.Inputs.First();
                return input.Mode == OutputMode.Standard ? InnoSetupGenerator.Generate(input, "CAPTURED_PAYLOAD", "CAPTURED_OUTPUT") : PortableAppsGenerator.Generate(input);
            });
            Scanning(false);
            ShowDocumentDialog("Generated Source · Not Executed", () => sourcePreview, null);
        }
        catch (Exception error) { Scanning(false); ShowError(error); }
    }
    private async Task ExecuteReviewedPlanAsync()
    {
        if (reviewedPlan?.Plan is not { } plan || projectSession == null) return;
        CommitProfileViews(); CommitOutputChoices();
        Scanning(true); string currentRevision; try { currentRevision = await Task.Run(() => projectSession.CreateSnapshot().Revision); } finally { Scanning(false); }
        if (currentRevision != plan.Snapshot.Revision) { ShowError(new UserInputException("The project changed after review. Validate the complete plan again.")); return; }
        var replacements = plan.Outputs.Where(o => o.Exists).Select(o => o.Path).ToArray();
        if (replacements.Length > 0 && MessageBox.Show(this, "Replace the reviewed outputs? Existing data is preserved until publication succeeds.\n" + string.Join("\n", replacements), "Review Output Replacement", MessageBoxButton.OKCancel, MessageBoxImage.Question, MessageBoxResult.Cancel) != MessageBoxResult.OK) return;
        busy = true; cancellation = new(); idePage = "Guided"; AddActivity("Build Started", plan.PlanHash); Render();
        Exception? buildFailure = null;
        try
        {
            var progress = new Progress<BatchBuildPhase>(phase => { AddActivity("Build Phase", phase.ToString()); Hint.Text = phase.ToString() + " · Cancellation Keeps Recovery Evidence"; });
            var results = await new BuildService(AppContext.BaseDirectory, StateDirectory).ExecutePlanAsync(plan, replacements, cancellation.Token, progress);
            lastBuildResults = results;
            output = string.Join("\n", results.Select(r => r.OutputPath)); cleanupWarning = string.Join("\n", results.Select(r => r.CleanupWarning).Where(w => !string.IsNullOrWhiteSpace(w))); if (cleanupWarning.Length == 0) cleanupWarning = null;
            finished = true; AddActivity("Compiled", string.Join(",", results.Select(r => Path.GetFileName(r.OutputPath)))); await RecordProjectBuildAsync(plan.Inputs.Select(i => i.Mode));
        }
        catch (Exception error) { AddActivity(error is OperationCanceledException ? "Cancelled" : "Incomplete", error.GetType().Name); buildFailure = error; }
        finally { busy = false; cancellation.Dispose(); cancellation = null; Render(); if (buildFailure != null) ShowError(buildFailure); if (closingAfterCancel) Close(); }
    }
}
