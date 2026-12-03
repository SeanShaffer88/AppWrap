using System.Windows;
using System.Windows.Controls;
using AppWrap.Core.Audit;
using AppWrap.Core.Projects;

namespace AppWrap.Gui;

public partial class MainWindow
{
    private string taskDeskDataTab = "Metadata";
    private void RenderAutomaticTaskDesk(StackPanel panel)
    {
        DeskStepHeader.Visibility = Visibility.Collapsed;
        Hint.Visibility = taskDeskCompact ? Visibility.Collapsed : Visibility.Visible;
        Question.Text = "What Would You Like To Do?";
        if (portabilizationOptionsOpen && Authoring.Complexity == ComplexityMode.Advanced)
        {
            RenderPortabilizationOptions(panel); return;
        }
        if (taskDeskCompact && portabilizationPlan?.Decisions.Any(d => d.Blocking) == true) panel.Children.Add(PortabilizationText("Make A Program Portable · Input Required", "DeskCurrentTask", 27));
        else RenderTaskRows(panel, false);
        PortabilizationDeskPath(panel, "Source", "Source", "PortabilizationSource", false);
        PortabilizationDeskPath(panel, "Output", "Destination", "PortabilizationDestination", true);
        RenderPortabilizationStages(panel);
        var tabs = new Grid { Margin = new(0, 3, 0, 4) };
        string[] names = Authoring.Complexity == ComplexityMode.Advanced ? ["Metadata", "File Data", "Registry Data", "Launcher", "Build Options"] : ["Metadata", "File Data", "Registry Data", "Options"];
        if (!names.Contains(taskDeskDataTab)) taskDeskDataTab = "Metadata";
        for (int i = 0; i < names.Length; i++)
        {
            tabs.ColumnDefinitions.Add(new()); string tab = names[i];
            var button = Identify(new Button { Content = tab, FontSize = 16, MinHeight = 30, Padding = new(6, 1, 6, 1), Margin = new(0, 0, 3, 0) }, "DeskTab" + tab.Replace(" ", ""));
            button.SetResourceReference(Control.BackgroundProperty, taskDeskDataTab == tab ? "AccentSubtle" : "Surface");
            button.SetResourceReference(Control.BorderBrushProperty, taskDeskDataTab == tab ? "Accent" : "Border");
            button.Click += (_, _) => { taskDeskDataTab = tab; Render(); }; Grid.SetColumn(button, i); tabs.Children.Add(button);
        }
        panel.Children.Add(tabs);
        switch (taskDeskDataTab)
        {
            case "Metadata": RenderAutomaticMetadata(panel); break;
            case "Launcher": RenderTaskDeskLauncher(panel); break;
            case "Build Options":
                panel.Children.Add(PortabilizationText("Network: Blocked · offline analysis is mandatory. Exit: wait for owned app and children. Limits and recovery are explicit Advanced options.", "DeskBuildPolicy", 54));
                if (projectSession != null) PortabilizationAction(panel, "Build Current Project…", "DeskProjectBuild", () => NavigateDeskIde("Build Plan"));
                break;
            case "Options":
                panel.Children.Add(PortabilizationText("Optional launch, documented argument vector, local recipe and finite capture limits.", "DeskOptionSummary", 32)); break;
            default:
                if (Authoring.Complexity == ComplexityMode.Advanced) RenderTaskDeskRuleTable(panel, taskDeskDataTab == "Registry Data");
                else panel.Children.Add(PortabilizationText(taskDeskDataTab == "File Data" ? "File rules are derived only from captured app-specific data. No captured file rules yet." : "Registry rules require app-specific runtime evidence. Shared integration is excluded.", "DeskDataScope", 44));
                break;
        }
        var bar = new WrapPanel { Margin = new(0, 4, 0, 0) };
        PortabilizationAction(bar, "Review Plan", "PortabilizationPreview", () => RunPortabilizationAsync(false));
        PortabilizationAction(bar, "Use Existing Folder", "PortabilizationManual", UseManualPortabilization);
        PortabilizationAction(bar, "Advanced Options", "PortabilizationAdvanced", () => { portabilizationOptionsOpen = true; ComplexityPicker.SelectedIndex = 1; Render(); });
        if (portabilizationPlan != null) PortabilizationAction(bar, "Plan Details…", "PortabilizationPlanDetails", () => ShowDocumentDialog("Isolated Workflow Plan", () => System.Text.Json.JsonSerializer.Serialize(portabilizationPlan, new System.Text.Json.JsonSerializerOptions { WriteIndented = true }), null));
        if (portabilizationPreviousResult != null) PortabilizationAction(bar, "Prior Recovery…", "PortabilizationPriorResult", () => ShowDocumentDialog("Prior Capture And Recovery", () => System.Text.Json.JsonSerializer.Serialize(portabilizationPreviousResult, new System.Text.Json.JsonSerializerOptions { WriteIndented = true }), null));
        panel.Children.Add(bar);
        var readiness = PortabilizationText(portabilizationPlan?.PrerequisiteSummary ?? "Existing Sandboxie readiness is checked before execution. No host fallback.", "PortabilizationReadiness", 25);
        readiness.FontSize = 16; readiness.ToolTip = readiness.Text;
        // Compact mode keeps the complete prerequisite explanation available in the inspector/details.
        if (!taskDeskCompact || portabilizationPlan != null) panel.Children.Add(readiness);
        if (portabilizationPlan?.Decisions.FirstOrDefault(d => d.Blocking) is { } decision) Error.Text = decision.Message;
    }
    private void PortabilizationDeskPath(StackPanel panel, string label, string key, string id, bool destination)
    {
        var holder = new StackPanel(); PortabilizationPath(holder, label, key, id, destination);
        // Reuse the exact existing chooser/draft events; arrange its actual label and input in one row.
        var heading = (TextBlock)holder.Children[0]; var input = (Grid)holder.Children[1];
        holder.Children.Clear(); input.Margin = new(0); heading.Margin = new(0, 0, 8, 0); heading.VerticalAlignment = VerticalAlignment.Center;
        var row = new Grid { Margin = new(0, 0, 0, 3) }; row.ColumnDefinitions.Add(new() { Width = new GridLength(75) }); row.ColumnDefinitions.Add(new());
        row.Children.Add(heading); Grid.SetColumn(input, 1); row.Children.Add(input); panel.Children.Add(row);
    }
    private void RenderAutomaticMetadata(StackPanel panel)
    {
        var row = new Grid();
        foreach (var (key, title, fallback, index) in new[] {
            ("Name", "Name", projectSession?.Project.Name ?? portabilizationPlan?.Metadata.AppName ?? "", 0),
            ("Version", "Version", projectSession?.Authoring.AppVersion ?? portabilizationPlan?.Metadata.AppVersion ?? "", 1),
            ("Publisher", "Publisher", portabilizationPlan?.Metadata.Publisher ?? "", 2) })
        {
            row.ColumnDefinitions.Add(new()); var field = new DockPanel { Margin = new(0, 0, 8, 0) };
            var label = new TextBlock { Text = title, FontSize = 16, VerticalAlignment = VerticalAlignment.Center, Margin = new(0, 0, 5, 0) }; DockPanel.SetDock(label, Dock.Left); field.Children.Add(label);
            var input = Identify(new TextBox { Text = PortabilizationDraft(key, fallback), FontSize = 18, MinHeight = 34, Padding = new(5, 2, 5, 2), ToolTip = "Optional explicit override; detected metadata is recorded in the result. Unknown optional fields stay empty." }, "Portabilization" + key);
            input.TextChanged += (_, _) => SetPortabilizationDraft(key, input.Text); field.Children.Add(input); Grid.SetColumn(field, index); row.Children.Add(field);
        }
        panel.Children.Add(row);
    }
    private void RenderPortabilizationStages(StackPanel panel)
    {
        var band = new Grid { Margin = new(0, 3, 0, 3) };
        string active = portabilizationProgress?.Stage switch {
            PortabilizationStage.Installing or PortabilizationStage.Extracting => "Isolate",
            PortabilizationStage.CapturingInstall or PortabilizationStage.CapturingRuntime or PortabilizationStage.Exercising => "Capture",
            PortabilizationStage.Synthesizing or PortabilizationStage.Building => "Configure",
            PortabilizationStage.Validating => "Validate", _ => "Inspect" };
        int index = 0;
        foreach (var title in new[] { "Inspect", "Isolate", "Capture", "Configure", "Validate" })
        {
            band.ColumnDefinitions.Add(new()); var label = Identify(new TextBlock { Text = title, FontSize = 18, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center }, "DeskStage" + title);
            var tile = new Border { Child = label, CornerRadius = new(4), BorderThickness = new(1), Padding = new(4, 3, 4, 3), Margin = new(0, 0, 3, 0), ToolTip = auditBusy ? "Current observed stage: " + portabilizationProgress?.Stage : "Planned stage; no execution or validation is implied." };
            tile.SetResourceReference(Border.BackgroundProperty, auditBusy && active == title ? "AccentSubtle" : "Surface"); tile.SetResourceReference(Border.BorderBrushProperty, auditBusy && active == title ? "Accent" : "Border");
            Grid.SetColumn(tile, index++); band.Children.Add(tile);
        }
        panel.Children.Add(band);
    }
    private bool RenderResultLaunchChoice(StackPanel panel)
    {
        var decision = portabilizationResult?.Decisions.FirstOrDefault(d => d.Code == "LaunchChoiceRequired" && d.Choices.Length > 0);
        if (decision == null) return false;
        panel.Children.Add(PortabilizationText(decision.Message, "PortabilizationChoiceLabel", 60));
        var choices = Identify(new ComboBox { ItemsSource = decision.Choices.ToArray(), SelectedItem = decision.Choices.Contains(PortabilizationDraft("Launch")) ? PortabilizationDraft("Launch") : null, FontSize = 18, MinHeight = 38, MaxDropDownHeight = 180 }, "PortabilizationLaunchChoice");
        choices.SelectionChanged += (_, _) =>
        {
            if (choices.SelectedItem is not string launch) return;
            // Preserve the prior durable capture/result while a new explicit request is planned.
            Authoring.RawFields[PortabilizationDraftPrefix + "Launch"] = launch; portabilizationRevision++;
            portabilizationPlan = null; portabilizationError = null; RefreshTaskDeskInspector();
        };
        panel.Children.Add(choices);
        panel.Children.Add(PortabilizationText("Choose once, then continue into the new sibling folder below. The original output and recovery evidence stay intact; a new plan rechecks source and output identities.", "PortabilizationChoiceScope", 88));
        panel.Children.Add(PortabilizationText("New output folder (editable)", "PortabilizationContinuationLabel", 27));
        var destination = Identify(new TextBox { Text = portabilizationContinuationDestination ?? "", FontSize = 18, MinHeight = 36, Padding = new(6, 3, 6, 3) }, "PortabilizationContinuationOutput");
        destination.TextChanged += (_, _) => { portabilizationContinuationDestination = destination.Text; portabilizationRevision++; portabilizationPlan = null; RefreshTaskDeskInspector(); };
        panel.Children.Add(destination);
        NextButton.Content = "Continue With Selected App";
        NextButton.IsEnabled = choices.SelectedItem is string;
        choices.SelectionChanged += (_, _) => NextButton.IsEnabled = choices.SelectedItem is string;
        PortabilizationAction(panel, "Prior Capture And Recovery…", "PortabilizationPriorResult", () => ShowDocumentDialog("Prior Capture And Recovery", () => System.Text.Json.JsonSerializer.Serialize(portabilizationResult, new System.Text.Json.JsonSerializerOptions { WriteIndented = true }), null));
        return true;
    }
}
