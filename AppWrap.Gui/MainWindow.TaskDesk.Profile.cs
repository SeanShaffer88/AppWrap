using System.Windows;
using System.Windows.Controls;
using AppWrap.Core.PortableProfiles;

namespace AppWrap.Gui;

public partial class MainWindow
{
    private int taskDeskRulePage;
    private string? taskDeskRuleId;
    private void RenderTaskDeskRuleTable(StackPanel panel, bool registry)
    {
        var category = registry ? ProfileCategory.Registry : ProfileCategory.DataFilesFolders;
        var rows = profileState.Rows(category);
        int size = taskDeskCompact ? 1 : 3;
        int pages = Math.Max(1, (rows.Count + size - 1) / size); taskDeskRulePage = Math.Clamp(taskDeskRulePage, 0, pages - 1);
        var header = new Grid(); foreach (var _ in Enumerable.Range(0, 4)) header.ColumnDefinitions.Add(new());
        string[] titles = registry ? ["Registry Location", "Handling", "Portable Store", "On Exit"] : ["File Location", "Handling", "Portable Store", "On Exit"];
        for (int i = 0; i < 4; i++) { var label = new TextBlock { Text = titles[i], FontSize = 16, FontWeight = FontWeights.SemiBold, Margin = new(3, 2, 3, 2) }; label.SetResourceReference(TextBlock.ForegroundProperty, "Accent"); Grid.SetColumn(label, i); header.Children.Add(label); }
        panel.Children.Add(header);
        foreach (var row in rows.Skip(taskDeskRulePage * size).Take(size))
        {
            var cells = new Grid(); foreach (var _ in Enumerable.Range(0, 4)) cells.ColumnDefinitions.Add(new());
            string Cell(int index) => row.Cells.Count > index ? row.Cells[index] : "";
            string[] values = [Cell(2), Cell(1), Cell(3), Cell(5)];
            for (int i = 0; i < values.Length; i++) { var label = new TextBlock { Text = values[i], FontSize = 16, TextWrapping = TextWrapping.NoWrap, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new(3, 0, 3, 0) }; Grid.SetColumn(label, i); cells.Children.Add(label); }
            var choose = Identify(new Button { Content = cells, HorizontalContentAlignment = HorizontalAlignment.Stretch, MinHeight = 32, FontSize = 16, Padding = new(2, 1, 2, 1), ToolTip = "Draft: " + row.Status + " · " + row.StatusNote }, "DeskRule" + row.Id);
            choose.SetResourceReference(Control.BackgroundProperty, taskDeskRuleId == row.Id ? "AccentSubtle" : "InputSurface");
            choose.Click += (_, _) => { taskDeskRuleId = row.Id; Render(); }; panel.Children.Add(choose);
        }
        if (rows.Count == 0) panel.Children.Add(PortabilizationText("No canonical project rules in this category.", "DeskRulesEmpty", 28));
        var actions = new WrapPanel { Margin = new(0, 3, 0, 0) };
        bool editable = projectSession != null;
        Button Add(string text, string id, Action action, bool enabled = true)
        {
            var button = SmallButton(text, id); button.IsEnabled = editable && enabled; button.Click += (_, _) => action(); actions.Children.Add(button); return button;
        }
        Add("Add Rule", "DeskRuleAdd", () => { taskDeskRuleId = profileState.AddDefaultRow(category); StoreAllProfileDocuments(); Render(); });
        var selected = rows.FirstOrDefault(r => r.Id == taskDeskRuleId);
        Add("Edit", "DeskRuleEdit", () => { if (selected != null) EditProfileRule(selected); }, selected != null);
        Add("Remove", "DeskRuleRemove", () => { if (selected != null) { profileState.RemoveRow(selected.Id); taskDeskRuleId = null; StoreAllProfileDocuments(); Render(); } }, selected?.CanRemove == true);
        Add("Import…", "DeskRuleImport", LoadProfileFile);
        if (taskDeskRulePage > 0) PortabilizationAction(actions, "Previous", "DeskRulePrevious", () => { taskDeskRulePage--; Render(); });
        if (taskDeskRulePage + 1 < pages) PortabilizationAction(actions, "More", "DeskRuleNext", () => { taskDeskRulePage++; Render(); });
        panel.Children.Add(actions);
        string scopeText = taskDeskCompact
            ? editable ? "Project drafts only. Build Current Project applies them; automatic runs use captured rules and the local recipe."
                : "Open a captured project or existing app folder to edit rules. Automatic rules need captured evidence and a local recipe."
            : editable ? "Canonical project drafts · " + profileState.Mode + ". Use Build Current Project to apply them; a new automatic run derives fresh captured rules and recipe overrides."
                : "Open a captured project or an existing application folder to edit canonical rules. Automatic rules require observed evidence and the local recipe.";
        var scope = PortabilizationText(scopeText, "DeskRuleScope", 52);
        if (taskDeskCompact) scope.FontSize = 16;
        scope.TextTrimming = TextTrimming.None;
        panel.Children.Add(scope);
    }
    private void RenderTaskDeskLauncher(StackPanel panel)
    {
        var pair = new Grid(); pair.ColumnDefinitions.Add(new()); pair.ColumnDefinitions.Add(new());
        var left = new StackPanel { Margin = new(0, 0, 10, 0) }; var right = new StackPanel(); Grid.SetColumn(right, 1); pair.Children.Add(left); pair.Children.Add(right); panel.Children.Add(pair);
        if (projectSession == null)
        {
            void Field(StackPanel target, string label, string key)
            {
                target.Children.Add(PortabilizationText(label, "DeskLauncher" + key + "Label", 26));
                var field = Identify(new TextBox { Text = PortabilizationDraft(key), FontSize = 18, MinHeight = 34, Padding = new(5, 2, 5, 2) }, "Portabilization" + key); field.TextChanged += (_, _) => SetPortabilizationDraft(key, field.Text); target.Children.Add(field);
            }
            Field(left, "Launch file (relative, optional)", "Launch"); Field(right, "Local exercise/native/value recipe", "Recipe");
        }
        else
        {
            void Entry(StackPanel target, string label, string key)
            {
                var entry = profileState.WorkingProfile.Launcher.AllEntries.FirstOrDefault(e => e.Section == "Launch" && e.Key.Equals(key, StringComparison.OrdinalIgnoreCase));
                TextField(target, label, entry?.Value ?? "", text =>
                {
                    var row = profileState.Rows(ProfileCategory.OverviewLaunch).FirstOrDefault(r => r.Section == "Launch" && r.Key.Equals(key, StringComparison.OrdinalIgnoreCase));
                    if (row == null) profileState.AddEntry(PortableDocumentKind.Launcher, "Launch", key, text); else profileState.UpdateRowValue(row.Id, text);
                    StoreAllProfileDocuments();
                }, draftKey: "TaskDesk.Launch." + key);
            }
            Entry(left, "Arguments (optional · project)", "CommandLineArguments"); Entry(right, "Working folder (project)", "WorkingDirectory");
            PortabilizationAction(panel, "Edit Launcher.ini…", "DeskLauncherIni", () => ShowDocumentDialog("Canonical Launcher.ini", () => profileState.GetDocumentText(PortableDocumentKind.Launcher), text => { StoreProfileDocument(PortableDocumentKind.Launcher, text); CommitProfileViews(); }));
        }
        panel.Children.Add(PortabilizationText("Network: Blocked. The isolated service waits for owned app/child lifetime. Automatic exercise arguments come from the local recipe; project launch fields apply to canonical project builds.", "DeskLauncherPolicy", 64));
    }
}
