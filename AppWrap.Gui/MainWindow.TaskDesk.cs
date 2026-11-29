using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Wizard;
using AppWrap.Core.PortableProfiles;
using AppWrap.Core.Projects;

namespace AppWrap.Gui;

public partial class MainWindow
{
    private bool taskDeskCompact = true;
    private string? taskDeskUtility;
    private int taskDeskInspectorPage;

    private void TaskDeskSizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (Page == null) return;
        bool compact = e.NewSize.Width < 1360 || e.NewSize.Height < 760;
        if (compact == taskDeskCompact) return;
        taskDeskCompact = compact;
        _ = Dispatcher.BeginInvoke(new Action(Render));
    }
    private void RefreshTaskDeskShell()
    {
        DeskRailColumn.Width = new(taskDeskCompact ? 132 : 156);
        DeskInspectorColumn.Width = new(taskDeskCompact ? 0 : 278);
        DeskInspectorHost.Visibility = taskDeskCompact ? Visibility.Collapsed : Visibility.Visible;
        DeskInspectorButton.Visibility = taskDeskCompact ? Visibility.Visible : Visibility.Collapsed;
        ProjectStatus.Visibility = taskDeskCompact ? Visibility.Collapsed : Visibility.Visible;
        HeaderBar.Padding = new(16, 6, 16, 6);
        HeaderBar.Visibility = Visibility.Visible;
        Question.FontSize = taskDeskCompact ? 23 : 27;
        Hint.Margin = new(0, 3, 0, 7);
        Hint.Visibility = Visibility.Visible;
        DeskStepHeader.Visibility = Visibility.Visible;
        DeskNavigation.IsEnabled = !NavigationBusy;
        foreach (var button in new[] { DeskHome, DeskProjects, DeskTools, DeskActivity })
        {
            bool selected = button == DeskHome ? showingHome && taskDeskUtility == null : button == DeskProjects ? taskDeskUtility == "Projects" : button == DeskTools ? taskDeskUtility == "Tools" : idePage == "Activity" && taskDeskUtility == null;
            button.SetResourceReference(Control.BackgroundProperty, selected ? "AccentSubtle" : "Surface");
            button.SetResourceReference(Control.BorderBrushProperty, selected ? "Accent" : "Surface");
        }
        RefreshTaskDeskInspector();
    }
    private void RefreshTaskDeskInspector()
    {
        if (DeskInspectorContent == null || taskDeskCompact) return;
        var panel = new StackPanel(); RenderTaskInspector(panel, false); DeskInspectorContent.Content = panel;
    }
    private void DeskProjectsClick(object sender, RoutedEventArgs e) => OpenDeskUtility("Projects");
    private void DeskToolsClick(object sender, RoutedEventArgs e) => OpenDeskUtility("Tools");
    private void DeskInspectorClick(object sender, RoutedEventArgs e) => OpenDeskUtility("Inspector");
    private void DeskActivityClick(object sender, RoutedEventArgs e) => NavigateDeskIde("Activity");
    private void OpenDeskUtility(string page)
    {
        if (NavigationBusy) return;
        CommitNavigationViews(); taskDeskUtility = page; Render();
    }
    private void NavigateDeskIde(string page)
    {
        if (NavigationBusy) return;
        CommitNavigationViews(); taskDeskUtility = null;
        auditPanelOpen = templateOpen = testPanelOpen = configOpen = false;
        showingHome = false; idePage = page; Render();
    }
    private void RenderDeskUtility(StackPanel panel)
    {
        QuestionBlock.Visibility = HeaderBar.Visibility = Visibility.Visible;
        Question.Text = taskDeskUtility ?? "Task Desk";
        Hint.Text = "The current project and every inactive draft remain available.";
        DeskStepHeader.Visibility = Steps.Visibility = Visibility.Collapsed;
        NextButton.Visibility = BackButton.Visibility = Visibility.Collapsed;
        if (taskDeskUtility == "Inspector") { RenderTaskInspector(panel, true); return; }
        void Action(string title, string id, Action action) => PortabilizationAction(panel, title, id, action);
        if (taskDeskUtility == "Projects")
        {
            panel.Children.Add(PortabilizationText(projectSession == null ? "No project open" : name + " · " + version, "DeskProjectIdentity", 50));
            Action("Open Existing Project…", "DeskOpenProject", OpenProjectFile);
            if (projectSession != null) Action("Edit Project Configuration", "DeskEditProject", () => { ComplexityPicker.SelectedIndex = 1; NavigateDeskIde("Project"); });
            Action("Return To Current Task", "DeskReturn", () => { taskDeskUtility = null; Render(); });
            return;
        }
        panel.Children.Add(PortabilizationText("Local tools use the same canonical project and explicit execution boundaries.", "DeskToolsScope", 54));
        Action("Analyze Setup Or Archive", "DeskAnalyze", () => { taskDeskUtility = null; OpenAuditPanel(); });
        Action("Create From Template", "DeskTemplate", () => { taskDeskUtility = null; OpenTemplatePanel(); });
        if (projectSession != null) Action("Review Complete Build Plan", "DeskBuildPlan", () => NavigateDeskIde("Build Plan"));
        Action("View Activity", "DeskViewActivity", () => NavigateDeskIde("Activity"));
        Action("Return To Current Task", "DeskReturn", () => { taskDeskUtility = null; Render(); });
    }

    private void RenderTaskRows(StackPanel panel, bool selectFresh)
    {
        bool horizontal = !showingHome && Authoring.Complexity == AppWrap.Core.Projects.ComplexityMode.Advanced;
        var row = new Grid(); int taskIndex = 0;
        foreach (var (intent, title, detail) in new[] {
            (WorkflowIntent.Setup, "Create Windows Setup", "Package a program folder into a Windows setup EXE."),
            (WorkflowIntent.MakePortable, "Make A Program Portable", "Inspect, capture and validate in owned isolated boxes."),
            (WorkflowIntent.PackageAlreadyPortable, "Package A Portable App", "Create a PortableApps.com installer for an already portable app.") })
        {
            var content = new Grid(); content.ColumnDefinitions.Add(new() { Width = new GridLength(28) }); content.ColumnDefinitions.Add(new() { Width = new GridLength(taskDeskCompact ? 260 : 280) }); content.ColumnDefinitions.Add(new());
            bool selected = !showingHome && CurrentIntent == intent;
            content.Children.Add(new TextBlock { Text = selected ? "●" : "○", FontSize = 18, VerticalAlignment = VerticalAlignment.Center });
            var heading = new TextBlock { Text = title, FontSize = 18, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.NoWrap, VerticalAlignment = VerticalAlignment.Center }; Grid.SetColumn(heading, 1); content.Children.Add(heading);
            var description = new TextBlock { Text = detail, FontSize = 16, TextWrapping = TextWrapping.NoWrap, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center, Margin = new(10, 0, 0, 0) }; Grid.SetColumn(description, 2); content.Children.Add(description);
            if (horizontal) { content.ColumnDefinitions[1].Width = new(1, GridUnitType.Star); content.ColumnDefinitions[2].Width = new(0); heading.FontSize = 16; description.Visibility = Visibility.Collapsed; }
            var button = Identify(new Button { Content = content, HorizontalContentAlignment = HorizontalAlignment.Stretch, Padding = new(8, 1, 8, 1), MinHeight = 34, Margin = new(0, 0, 0, 2), IsEnabled = !NavigationBusy }, "Workflow" + intent);
            button.SetResourceReference(Control.BackgroundProperty, selected ? "AccentSubtle" : "Surface"); button.SetResourceReference(Control.BorderBrushProperty, selected ? "Accent" : "Border");
            System.Windows.Automation.AutomationProperties.SetName(button, title);
            button.Click += (_, _) => SelectWorkflowIntent(intent, selectFresh && projectSession == null);
            if (horizontal) { row.ColumnDefinitions.Add(new()); Grid.SetColumn(button, taskIndex++); button.Margin = new(0, 0, 4, 4); row.Children.Add(button); }
            else panel.Children.Add(button);
        }
        if (horizontal) panel.Children.Add(row);
    }
    private void RenderTaskInspector(StackPanel panel, bool fullPage)
    {
        var metadata = portabilizationResult?.Metadata ?? portabilizationPlan?.Metadata;
        string identity = metadata == null ? (projectSession == null ? "No application selected" : name + " · " + version) : metadata.AppName + " · " + metadata.AppVersion;
        string outputText = auditPanelOpen && !portabilizationLegacyAudit ? portabilizationResult?.Artifacts.FirstOrDefault()?.Path ?? (portabilizationResult?.Decisions.Any(d => d.Code == "LaunchChoiceRequired") == true ? portabilizationContinuationDestination ?? PortabilizationDraft("Destination", "Choose a new portable folder") : PortabilizationDraft("Destination", "Choose a new portable folder")) : output.Length > 0 ? output : "Outputs: " + WorkflowStart.Summary(Authoring);
        string launch = auditPanelOpen && !portabilizationLegacyAudit ? PortabilizationDraft("Launch", portabilizationPlan?.SelectedLaunchExecutable ?? "Launch file not resolved") : executable.Length > 0 ? executable : "No launch file selected";
        string data = portabilizationResult == null ? "No runtime preservation or validation result yet." : "Validation: " + portabilizationResult.Validation + " · coverage records: " + portabilizationResult.Coverage.Length;
        var cards = new List<(string, string)> { ("Application", identity), ("Planned Outputs", outputText), ("Launcher", launch), ("Data Handling", data), ("Summary", auditPanelOpen && !portabilizationLegacyAudit ? (portabilizationResult?.Stage.ToString() ?? "Isolated workflow · not executed") : WorkflowStart.Summary(Authoring)) };
        if (Authoring.Complexity == ComplexityMode.Advanced)
        {
            cards.Add(("Rule Summary", profileState.Rows(ProfileCategory.Registry).Count + " registry draft rows · " + profileState.Rows(ProfileCategory.DataFilesFolders).Count + " file draft rows · " + profileState.Mode));
            var text = profileState.GetDocumentText(PortableDocumentKind.Launcher);
            cards.Add(("Live Launcher Preview", text.Length == 0 ? "No canonical launcher text yet" : text.Length <= 180 ? text : text[..180] + "…"));
            cards.Add(("Coverage", portabilizationResult == null ? "Not run. No preservation or portability success claimed." : portabilizationResult.Strategy + " · " + portabilizationResult.Validation));
        }
        int pageSize = fullPage || taskDeskCompact ? 2 : TaskDeskRoot.ActualHeight < 900 ? 3 : 5;
        int pages = (cards.Count + pageSize - 1) / pageSize; taskDeskInspectorPage = Math.Clamp(taskDeskInspectorPage, 0, pages - 1);
        foreach (var (card, index) in cards.Select((card, index) => (card, index)).Skip(taskDeskInspectorPage * pageSize).Take(pageSize))
        {
            var body = new StackPanel(); var title = PortabilizationText(card.Item1, "DeskInspectorTitle" + index, 27); title.FontWeight = FontWeights.SemiBold; title.SetResourceReference(TextBlock.ForegroundProperty, "Accent"); body.Children.Add(title);
            body.Children.Add(PortabilizationText(card.Item2, "DeskInspectorValue" + index, fullPage ? 70 : 58));
            var border = new Border { Child = body, BorderThickness = new(1), CornerRadius = new(4), Padding = new(10, 6, 10, 6), Margin = new(0, 0, 0, 8) }; border.SetResourceReference(Border.BorderBrushProperty, "Border"); border.SetResourceReference(Border.BackgroundProperty, "InputSurface"); panel.Children.Add(border);
        }
        if (fullPage || pages > 1)
        {
            var pager = new WrapPanel();
            if (taskDeskInspectorPage > 0) PortabilizationAction(pager, "Previous", "DeskInspectorPrevious", () => { taskDeskInspectorPage--; Render(); });
            if (taskDeskInspectorPage + 1 < pages) PortabilizationAction(pager, "More", "DeskInspectorNext", () => { taskDeskInspectorPage++; Render(); });
            if (fullPage) PortabilizationAction(pager, "Return To Task", "DeskReturn", () => { taskDeskUtility = null; Render(); }); panel.Children.Add(pager);
        }
    }
}
