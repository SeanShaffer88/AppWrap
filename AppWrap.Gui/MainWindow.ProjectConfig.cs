using System.Windows;
using System.Windows.Controls;
using AppWrap.Core;
using AppWrap.Core.Projects;

namespace AppWrap.Gui;
public partial class MainWindow
{
    private enum ConfigTab { AppInfo, Launcher, Installer, Project, CustomCode }
    private ProjectConfigWorkspace? configWorkspace;
    private bool configOpen;
    private ConfigTab configTab = ConfigTab.AppInfo;
    private bool configCustomInstaller;
    private int configFieldPage;
    private void OpenProjectConfig()
    { if (projectSession == null) return; CommitProfileViews(); configWorkspace = ProjectConfigWorkspace.Open(projectSession); configOpen = true; Render(); }
    private void OpenProjectConfigView(StackPanel panel)
    { if (projectSession == null) return; configWorkspace ??= ProjectConfigWorkspace.Open(projectSession); RenderProjectConfig(panel); }
    private static ProjectDocumentKind DocumentOf(ConfigTab tab) => tab == ConfigTab.AppInfo ? ProjectDocumentKind.AppInfo : tab == ConfigTab.Launcher ? ProjectDocumentKind.Launcher : ProjectDocumentKind.Installer;
    private void RenderProjectConfig(StackPanel panel)
    {
        var workspace = configWorkspace!; Question.Text = "Project Documents"; Hint.Text = "Canonical Drafts · Save Project Keeps Every Edit · Source Files Are Written Only By Explicit Export";
        NextButton.Visibility = BackButton.Visibility = Visibility.Collapsed;
        var tabs = new ComboBox { ItemsSource = Enum.GetValues<ConfigTab>(), SelectedItem = configTab, FontSize = 18 };
        tabs.SelectionChanged += (_, _) => { if (tabs.SelectedItem is ConfigTab selected) { configTab = selected; configFieldPage = 0; Render(); } }; panel.Children.Add(tabs);
        var bar = new WrapPanel(); var allDrafts = SmallButton("All Drafts And Includes…", "AllProjectDrafts"); allDrafts.Click += (_, _) => BrowseProjectDrafts(); bar.Children.Add(allDrafts); var done = SmallButton("Done — Drafts Kept", "ConfigDone"); done.Click += (_, _) => { configOpen = false; configWorkspace = null; RestoreProfileDocuments(); idePage = "Guided"; Render(); }; bar.Children.Add(done);
        var save = SmallButton("Save Complete Project", "ConfigSave"); save.Click += async (_, _) => await SaveCurrentProjectAsync(false); bar.Children.Add(save); panel.Children.Add(bar);
        if (configTab == ConfigTab.Project) { RenderBranding(panel); return; }
        if (configTab == ConfigTab.CustomCode)
        {
            var kind = configCustomInstaller ? CustomCodeKind.Installer : CustomCodeKind.Launcher;
            var choose = new ComboBox { ItemsSource = new[] { "Launcher Runtime Source", "Installer Runtime Source" }, SelectedIndex = configCustomInstaller ? 1 : 0 };
            choose.SelectionChanged += (_, _) => { configCustomInstaller = choose.SelectedIndex == 1; Render(); }; panel.Children.Add(choose);
            var path = ProjectConfigWorkspace.DisplayPathFor(kind);
            panel.Children.Add(Label(path + (Authoring.Complexity == ComplexityMode.Standard ? " · Standard: Read Only" : " · Updated Source Requires Fresh Review")));
            panel.Children.Add(new PagedTextEditor(() => workspace.ReadCustomCode(kind).Text, Authoring.Complexity == ComplexityMode.Advanced ? text => UpdateSessionDocument(path, "nsh", text) : null));
            var review = SmallButton("Review Updated Source…", "ConfigReviewSource"); review.Click += (_, _) => ReviewSource(new(path, path, "nsh", workspace.ReadCustomCode(kind).Text), kind == CustomCodeKind.Launcher ? "launcher" : "installer"); panel.Children.Add(review);
            var include = SmallButton("Add Local Include Draft…", "SourceIncludeAdd"); include.Click += (_, _) => AddIncludeDraft(); panel.Children.Add(include);
            panel.Children.Add(Label("Only the supported bounded runtime-source grammar can compile. Unsupported compiler actions remain preserved for export; review cannot waive that boundary.")); return;
        }
        var documentKind = DocumentOf(configTab);
        var fieldBar = new WrapPanel(); var guided = SmallButton("Guided Fields…", "ConfigGuidedFields");
        guided.Click += (_, _) => ShowFieldDialog(workspace, documentKind); fieldBar.Children.Add(guided);
        var validate = SmallButton("Validate Complete Build Plan", "ConfigValidateAll"); validate.Click += async (_, _) => { try { await ReviewPlanAsync(); } catch (Exception error) { ShowError(error); } }; fieldBar.Children.Add(validate); panel.Children.Add(fieldBar);
        panel.Children.Add(Label(workspace.DisplayPathFor(documentKind)));
        panel.Children.Add(new PagedTextEditor(() => workspace.GetDocumentText(documentKind), Authoring.Complexity == ComplexityMode.Advanced ? text => { workspace.SetDocumentText(documentKind, text); RestoreProfileDocuments(); } : null));
    }
    private void ShowFieldDialog(ProjectConfigWorkspace workspace, ProjectDocumentKind kind)
    {
        var dialog = new Window { Owner = this, Title = "Guided Document Fields", Width = Math.Min(950, SystemParameters.WorkArea.Width), Height = Math.Min(650, SystemParameters.WorkArea.Height), ResizeMode = ResizeMode.NoResize, Background = Background, Foreground = Foreground, FontSize = 18, WindowStartupLocation = WindowStartupLocation.CenterOwner };
        void RenderFields()
        {
            var panel = new StackPanel { Margin = new(20) }; var fields = workspace.FieldStates(kind);
            foreach (var state in fields.Skip(configFieldPage * 2).Take(2))
            { var captured = state.Field; TextField(panel, captured.Label + (captured.Required ? " (Required)" : " (Optional)"), state.Value ?? "", text => { workspace.SetField(captured, text); RestoreProfileDocuments(); }, draftKey: workspace.DisplayPathFor(kind) + ":" + captured.Section + "." + captured.Key); panel.Children.Add(Label(captured.Hint)); }
            var bar = new WrapPanel(); var previous = SmallButton("Previous Fields", "FieldsPrevious"); previous.Click += (_, _) => { configFieldPage = Math.Max(0, configFieldPage - 1); RenderFields(); }; var next = SmallButton("Next Fields", "FieldsNext"); next.Click += (_, _) => { configFieldPage = Math.Min(Math.Max(0, (fields.Count - 1) / 2), configFieldPage + 1); RenderFields(); }; var done = SmallButton("Done — Drafts Kept", "FieldsDone"); done.Click += (_, _) => { dialog.Close(); Render(); }; bar.Children.Add(previous); bar.Children.Add(next); bar.Children.Add(done); panel.Children.Add(bar); dialog.Content = panel;
        }
        RenderFields(); StyleOwnedWindow(dialog); dialog.ShowDialog();
    }
    private void AddIncludeDraft()
    {
        if (projectSession == null) return;
        var picker = new Microsoft.Win32.OpenFileDialog { Title = "Choose Source Include Inside The Source Folder", Filter = "Runtime Source|*.nsh;*.iss|All Files|*.*", CheckFileExists = true };
        if (picker.ShowDialog(this) != true) return;
        try
        {
            InputRules.SafePath(picker.FileName); if (!InputRules.IsWithin(picker.FileName, source) || new System.IO.FileInfo(picker.FileName).Length > 1_000_000) throw new UserInputException("Choose a local include inside the source folder, at most 1 MB.");
            var path = System.IO.Path.GetRelativePath(source, picker.FileName).Replace('\\', '/'); var text = System.IO.File.ReadAllText(picker.FileName);
            UpdateSessionDocument(path, System.IO.Path.GetExtension(path).TrimStart('.'), text); ReviewSource(new(path, path, "nsh", text), "source-include");
        }
        catch (Exception error) { ShowError(error); }
    }
}
