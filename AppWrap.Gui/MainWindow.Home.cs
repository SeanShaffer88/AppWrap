using System.Windows;
using System.Windows.Controls;
using AppWrap.Core;
using AppWrap.Core.Wizard;

namespace AppWrap.Gui;

public partial class MainWindow
{
    private bool showingHome = true;
    private WorkflowIntent? pendingWorkflowIntent;
    private string? workflowConflict;
    private int sourceToolsPage;
    private WorkflowIntent CurrentIntent => WorkflowStart.Intent(Authoring);
    private IReadOnlyList<WorkflowStep> ActiveSteps => WorkflowStart.Steps(Authoring);
    private WorkflowStep CurrentStep => WorkflowStart.CurrentStep(Authoring);
    // Compatibility for bounded editor/reset callers; the persisted navigation identity is always stable, never arithmetic.
    private int step { get => ActiveSteps.ToList().IndexOf(CurrentStep); set => Authoring.RawFields[WorkflowStart.StepKey] = ActiveSteps[Math.Clamp(value, 0, ActiveSteps.Count - 1)].ToString(); }
    private bool NavigationBusy => busy || scanning || testBusy || auditBusy || planningCancellation != null;
    private void HomeClick(object sender, RoutedEventArgs e)
    {
        if (NavigationBusy) return;
        CommitNavigationViews();
        templateOpen = auditPanelOpen = testPanelOpen = configOpen = false; // Close views only; keep their drafts/reports/workspace state.
        showingHome = true; idePage = "Home"; finished = false; Render();
    }
    private void CommitNavigationViews()
    {
        CommitProfileViews();
        // Output controls already commit their edits; unrelated navigation must not rewrite inactive raw hints.
        if (!showingHome && idePage == "Guided" && CurrentStep == WorkflowStep.OutputReview) CommitOutputChoices();
    }
    private void SelectWorkflowIntent(WorkflowIntent intent, bool applyFreshDefaults, bool forceTargetSelection = false)
    {
        if (NavigationBusy) return;
        bool fresh = applyFreshDefaults && pendingWorkflowIntent == null;
        bool resume = !fresh && !forceTargetSelection && CurrentIntent == intent;
        CommitNavigationViews();
        WorkflowStart.Select(Authoring, intent, fresh, forceTargetSelection);
        pendingWorkflowIntent = intent;
        if (!resume) SynchronizePortableChoice();
        workflowConflict = null; sourceToolsPage = 0;
        showingHome = false; idePage = "Guided"; step = 0;
        if (!resume) RestoreOutputForTarget();
        InvalidateReviewedPlan(); Render();
    }
    private void SynchronizePortableChoice()
    {
        bool changed = profileState.Mode != Authoring.PortableExecutionKind;
        configurePortable = Authoring.PortableExecutionKind == AppWrap.Core.PortableProfiles.PortableExecutionKind.Pal;
        profileState.SetMode(Authoring.PortableExecutionKind);
        if (projectSession != null && changed) profileViewDirty = true;
    }
    private void SetPortableReadiness(PortableReadiness choice)
    {
        WorkflowStart.SetReadiness(Authoring, choice); SynchronizePortableChoice(); CommitProfileViews(); InvalidateReviewedPlan(); Render();
    }
    private void RenderHome(StackPanel panel)
    {
        StepLabel.Text = ""; StepTopic.Text = ""; Steps.Visibility = Visibility.Collapsed;
        QuestionBlock.Visibility = HeaderBar.Visibility = Visibility.Visible;
        Question.Text = "What do you want to do?";
        Hint.Text = projectSession == null ? "Choose a starting point, or open an existing project." : "Your open project and every draft stay available. Choosing an action changes its active outputs.";
        NextButton.Visibility = BackButton.Visibility = Visibility.Collapsed; NextButton.IsDefault = false;
        void Card(WorkflowIntent intent, string title, string detail)
        {
            var content = new StackPanel();
            content.Children.Add(new TextBlock { Text = title, FontSize = 20, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap });
            content.Children.Add(new TextBlock { Text = detail, FontSize = 16, TextWrapping = TextWrapping.Wrap, Margin = new(0, 5, 0, 0) });
            var button = Identify(new Button { Content = content, HorizontalContentAlignment = HorizontalAlignment.Left, Padding = new(16, 8, 16, 8), MinHeight = 76, Margin = new(0, 0, 0, 6) }, "Workflow" + intent);
            System.Windows.Automation.AutomationProperties.SetName(button, title);
            button.Click += (_, _) => SelectWorkflowIntent(intent, projectSession == null); panel.Children.Add(button);
        }
        Card(WorkflowIntent.Setup, "Package a program into a setup", "Create a Windows installer for a program folder.");
        Card(WorkflowIntent.MakePortable, "Turn a program into a portable app", "Choose which settings travel with the app and how existing computer data is restored.");
        Card(WorkflowIntent.PackageAlreadyPortable, "Create a PortableApps.com installer", "Package a program that is already portable; keep its current behavior.");
    }
    private void RenderApplicationSource(StackPanel panel)
    {
        var columns = new Grid(); columns.ColumnDefinitions.Add(new() { Width = new GridLength(45, GridUnitType.Star) });
        columns.ColumnDefinitions.Add(new() { Width = new GridLength(16) }); columns.ColumnDefinitions.Add(new() { Width = new GridLength(55, GridUnitType.Star) });
        var left = Identify(new StackPanel(), "SourceLocationColumn"); var right = Identify(new StackPanel(), "SourceChoicesColumn");
        columns.Children.Add(left); Grid.SetColumn(right, 2); columns.Children.Add(right); panel.Children.Add(columns);
        SelectFile(left, "Application folder", "SourceFolder", Authoring.RawFields.TryGetValue("SourceDraft", out var draft) ? draft : source,
            BrowseSource, editable: true, commitPath: CommitSourceText, compact: true);
        RenderWorkflowChoices(right);
        var tools = new List<Button>();
        void Tool(string text, string id, Action action)
        {
            var button = Identify(new Button { Content = text, FontSize = 16, MinHeight = 36, Padding = new(12, 6, 12, 6), HorizontalAlignment = HorizontalAlignment.Left, Margin = new(0, 4, 0, 0) }, id);
            button.Click += (_, _) => action(); tools.Add(button);
        }
        if (loadedProject != null) Tool("Project configuration…", "ProjectConfigOpen", OpenProjectConfig);
        Tool("New project from template…", "TemplateOpen", OpenTemplatePanel);
        if (UsesPortable) Tool("Convert a setup or zip…", "AuditOpen", OpenAuditPanel);
        if (workflowConflict == null)
        {
            var row = new WrapPanel(); foreach (var button in tools) row.Children.Add(button); left.Children.Add(row);
            return;
        }
        // Exceptional saved-project conflict: keep the path and all portable choices visible while paging optional tools.
        sourceToolsPage = Math.Clamp(sourceToolsPage, 0, tools.Count);
        if (sourceToolsPage == 0)
        {
            var note = Label("Saved project restored. Apply this workflow explicitly to change its outputs."); note.FontSize = 16; note.TextWrapping = TextWrapping.Wrap; note.Margin = new(0, 4, 0, 2); left.Children.Add(note);
            var apply = Identify(new Button { Content = "Use This Workflow", FontSize = 16, MinHeight = 32, Padding = new(10, 3, 10, 3), HorizontalAlignment = HorizontalAlignment.Left }, "UsePendingWorkflow");
            apply.Click += (_, _) => { if (pendingWorkflowIntent is { } intent) SelectWorkflowIntent(intent, false, forceTargetSelection: true); }; left.Children.Add(apply);
        }
        else left.Children.Add(tools[sourceToolsPage - 1]);
        var pager = new StackPanel { Orientation = Orientation.Horizontal, Margin = new(0, 4, 0, 0) };
        var previous = Identify(new Button { Content = "Previous", FontSize = 16, MinHeight = 30, Padding = new(8, 2, 8, 2), IsEnabled = sourceToolsPage > 0 }, "SourceToolsPrevious");
        var next = Identify(new Button { Content = "More", FontSize = 16, MinHeight = 30, Padding = new(8, 2, 8, 2), IsEnabled = sourceToolsPage < tools.Count }, "SourceToolsNext");
        previous.Click += (_, _) => { sourceToolsPage--; Render(); }; next.Click += (_, _) => { sourceToolsPage++; Render(); };
        pager.Children.Add(previous); pager.Children.Add(new TextBlock { Text = $" {sourceToolsPage + 1} / {tools.Count + 1} ", FontSize = 16, VerticalAlignment = VerticalAlignment.Center }); pager.Children.Add(next); left.Children.Add(pager);
    }
    private void RenderWorkflowChoices(StackPanel panel)
    {
        if (CurrentIntent == WorkflowIntent.Setup)
        {
            var also = Identify(new CheckBox { Content = "Also create a PortableApps.com installer", FontSize = 18, IsChecked = Authoring.Targets.Contains(OutputMode.PortableApps), Margin = new(0, 0, 0, 4) }, "AlsoPortableInstaller");
            also.Checked += (_, _) => Toggle(true); also.Unchecked += (_, _) => Toggle(false); panel.Children.Add(also);
            var explanation = Label("Already portable, or configure its settings below."); explanation.FontSize = 16; explanation.TextWrapping = TextWrapping.Wrap; explanation.Margin = new(0, 0, 0, 4); panel.Children.Add(explanation);
            if (Authoring.Targets.Contains(OutputMode.PortableApps))
            {
                var readiness = WorkflowStart.Readiness(Authoring); var choices = new StackPanel();
                foreach (var (choice, caption) in new[] { (PortableReadiness.AlreadyPortable, "Already portable — keep current behavior"), (PortableReadiness.Configure, "Configure portable settings and cleanup") })
                {
                    var option = Identify(new RadioButton { GroupName = "PortableReadiness", Content = caption, IsChecked = readiness == choice, FontSize = 16, Margin = new(0, 2, 0, 4) }, "PortableReadiness" + choice);
                    option.Checked += (_, _) => SetPortableReadiness(choice); choices.Children.Add(option);
                }
                panel.Children.Add(choices);
                if (readiness == null) { var note = Label("Choose a portable behavior before continuing."); note.FontSize = 16; note.TextWrapping = TextWrapping.Wrap; note.Margin = new(0, 0, 0, 4); panel.Children.Add(note); }
            }
            void Toggle(bool selected)
            {
                CommitNavigationViews(); WorkflowStart.ToggleAlsoPortable(Authoring, selected);
                RestoreOutputForTarget(); InvalidateReviewedPlan(); Render();
            }
        }
        var summary = Identify(Label("Outputs: " + WorkflowStart.Summary(Authoring)), "SourceOutputSummary"); summary.FontSize = 16; summary.TextWrapping = TextWrapping.Wrap; summary.Margin = new(0, 0, 0, 4); panel.Children.Add(summary);
        if (WorkflowStart.HasSavedMismatch(Authoring)) { var mismatch = Identify(Label("Saved advanced outputs retained. Edit them in Advanced → Project."), "SavedTargetNote"); mismatch.FontSize = 16; mismatch.TextWrapping = TextWrapping.Wrap; mismatch.Margin = new(0); panel.Children.Add(mismatch); }
    }
    private void RequirePortableReadiness()
    {
        if (CurrentIntent == WorkflowIntent.Setup && Authoring.Targets.Contains(OutputMode.PortableApps) && WorkflowStart.Readiness(Authoring) == null)
            throw new UserInputException("Choose Already portable or Configure portable settings before continuing with the optional PortableApps.com installer.");
    }
    private void RequirePortableConfiguration()
    {
        if (CurrentIntent != WorkflowIntent.MakePortable || !configurePortable) return;
        var entries = profileState.WorkingProfile.Launcher.AllEntries;
        var configured = entries.Any(e => !(e.Section?.Equals("Launch", StringComparison.OrdinalIgnoreCase) == true && e.Key.StartsWith("ProgramExecutable", StringComparison.OrdinalIgnoreCase))
            && !(e.Section?.Equals("Activate", StringComparison.OrdinalIgnoreCase) == true && e.Key.Equals("Registry", StringComparison.OrdinalIgnoreCase)));
        var custom = projectSession?.Documents.Any(d => d.RelativePath.Equals(AppWrap.Core.Projects.PafLayout.LauncherCustomPath, StringComparison.OrdinalIgnoreCase) && !string.IsNullOrWhiteSpace(d.Text)) == true;
        if (!configured && !custom) throw new UserInputException("Configure the portable settings this program needs, or explicitly choose Use existing portable behavior. An empty launcher configuration does not convert a program's settings.");
    }
}
