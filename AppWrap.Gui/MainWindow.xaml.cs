using System.ComponentModel;
using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.Projects;
using AppWrap.Core.Wizard;
using Microsoft.Win32;

namespace AppWrap.Gui;

public partial class MainWindow : Window
{
    private bool scanning;
    private IReadOnlyList<string> executables = [];
    private string theme = ThemeCatalog.DefaultName;
    // FluentGruv TOKENS.md section 3: monospace for paths, logs and metrics.
    private static readonly FontFamily MonoFont = new("Consolas, Cascadia Mono, JetBrains Mono");
    private string source = "", pendingName = "", output = "";
    private string name { get => projectSession?.Project.Name ?? pendingName; set { if (projectSession != null) projectSession.Project.Name = value; else pendingName = value; InvalidateReviewedPlan(); } }
    private string version { get => Authoring.AppVersion; set { Authoring.AppVersion = value; InvalidateReviewedPlan(); } }
    private string executable { get => Authoring.MainExecutable; set { Authoring.MainExecutable = value; InvalidateReviewedPlan(); } }
    private string? icon { get => ResolveImage(projectSession?.Project.IconPath); set { if (projectSession != null) projectSession.Project.IconPath = StoreImage(value); InvalidateReviewedPlan(); } }
    private string? sidebar { get => ResolveImage(projectSession?.Project.SidebarImagePath); set { if (projectSession != null) projectSession.Project.SidebarImagePath = StoreImage(value); InvalidateReviewedPlan(); } }
    private string? setupIcon { get => ResolveImage(Authoring.SetupIconPath); set { Authoring.SetupIconPath = StoreImage(value); InvalidateReviewedPlan(); } }
    private string? ResolveImage(string? path) { try { return path == null ? null : ProjectStore.ResolveStoredPath(source, path); } catch (Exception error) when (error is ArgumentException or NotSupportedException) { return path; } }
    private string? StoreImage(string? path) { if (string.IsNullOrWhiteSpace(path)) return null; try { return ProjectStore.ToStoredPath(source, Path.GetFullPath(Path.IsPathRooted(path) ? path : Path.Combine(source, path))); } catch (Exception error) when (error is ArgumentException or NotSupportedException) { return path; } }
    private string? cleanupWarning;
    private bool busy, finished, closingAfterCancel;
    private bool startMenu { get => Authoring.CreateStartMenuShortcut; set { Authoring.CreateStartMenuShortcut = value; InvalidateReviewedPlan(); } }
    private bool desktop { get => Authoring.CreateDesktopShortcut; set { Authoring.CreateDesktopShortcut = value; InvalidateReviewedPlan(); } }
    private CancellationTokenSource? cancellation;
    private string StateDirectory => Path.Combine(AppContext.BaseDirectory, "Data");
    private OutputMode Mode => ActiveTargets.Contains(Authoring.SelectedOutput) ? Authoring.SelectedOutput : ActiveTargets.FirstOrDefault();
    private bool UsesStandard => ActiveTargets.Contains(OutputMode.Standard);
    private int FinishStep => ActiveSteps.ToList().IndexOf(WorkflowStep.FinishOptions);
    private int IconStep => ActiveSteps.ToList().IndexOf(WorkflowStep.Branding);
    private int TotalSteps => ActiveSteps.Count;
    private bool offerLaunch { get => Authoring.StandardOptions.OfferLaunchAfterInstall; set { Authoring.StandardOptions = Authoring.StandardOptions with { OfferLaunchAfterInstall = value }; InvalidateReviewedPlan(); } }
    private bool offerStartup { get => Authoring.StandardOptions.OfferStartWithWindows; set { Authoring.StandardOptions = Authoring.StandardOptions with { OfferStartWithWindows = value }; InvalidateReviewedPlan(); } }
    private bool offerWebsite { get => Authoring.StandardOptions.OfferDeveloperWebsite; set { Authoring.StandardOptions = Authoring.StandardOptions with { OfferDeveloperWebsite = value }; InvalidateReviewedPlan(); } }
    private string developerWebsite { get => Authoring.StandardOptions.DeveloperWebsite ?? ""; set { Authoring.StandardOptions = Authoring.StandardOptions with { DeveloperWebsite = value }; InvalidateReviewedPlan(); } }

    public MainWindow()
    {
        InitializeComponent();
        ThemePicker.ItemsSource = ThemeCatalog.Names;
        Loaded += (_, _) => { RestoreWindow(); ThemePicker.SelectedItem = theme; ThemeCatalog.Apply(theme, Application.Current.Resources); Render(); };
        Closing += OnClosing;
        SourceInitialized += (_, _) => ConfigureHorizontalResize();
        SystemParameters.StaticPropertyChanged += SystemPreferenceChanged;
        Closed += (_, _) => SystemParameters.StaticPropertyChanged -= SystemPreferenceChanged;
    }
    private void SystemPreferenceChanged(object? sender, PropertyChangedEventArgs e)
    { if (e.PropertyName == nameof(SystemParameters.HighContrast)) Dispatcher.Invoke(() => ThemeCatalog.Apply(theme, Application.Current.Resources)); }

    private static T Identify<T>(T control, string id) where T : DependencyObject
    { AutomationProperties.SetAutomationId(control, id); AutomationProperties.SetName(control, id switch { "SourceFolder" => "Application folder", "AppName" => "App name", "AppVersion" => "Version", "MainExecutable" => "Application launch file", "OutputPath" => "Finished package", "BrowseSourceFolder" => "Choose application folder", "BrowseOutputPath" => "Choose save location", "StartMenuShortcut" => "Start Menu shortcut", "DesktopShortcut" => "Desktop shortcut", "LauncherIcon" => "App icon", "BrowseLauncherIcon" => "Choose app icon", "SidebarImage" => "Sidebar image", "BrowseSidebarImage" => "Choose sidebar image", "NamingStyle" => "Filename style", "OutputFolder" => "Output folder", "BrowseOutputFolder" => "Choose output folder", "OfferLaunch" => "Offer to open the app (optional)", "OfferStartup" => "Offer Start with Windows (optional)", "OfferWebsite" => "Offer the developer website (optional)", "DeveloperWebsite" => "Developer website (optional)", _ => id }); return control; }

    private StackPanel Panel() { var panel = new StackPanel(); Page.Content = panel; return panel; }
    private TextBlock Label(string text) { var label = new TextBlock { Text = text, Margin = new Thickness(0, 0, 0, 8) }; label.SetResourceReference(TextBlock.ForegroundProperty, "Muted"); return label; }
    private void Scanning(bool value)
    { scanning = value; Page.IsEnabled = !value; ProjectToolbar.IsEnabled = !value; NextButton.IsEnabled = !value; BackButton.IsEnabled = !value; }
    /// <summary>
    /// Wires an editable path box to its commit action: Enter or focus loss
    /// commits the typed/pasted text. Enter is marked handled so it cannot
    /// also trigger the window's default Next button.
    /// </summary>
    private void WirePathCommit(TextBox box, Action<string> commit)
    {
        box.KeyDown += (_, e) => { if (e.Key == Key.Enter) { e.Handled = true; commit(box.Text); } };
        box.LostFocus += (_, _) => commit(box.Text);
    }

    private void SelectFile(StackPanel panel, string label, string id, string? selected, Action choose, bool optional = false, bool editable = false, Action<string>? commitPath = null, bool compact = false)
    {
        panel.Children.Add(Label(label));
        var grid = new Grid(); grid.ColumnDefinitions.Add(new() { Width = new GridLength(42) }); grid.ColumnDefinitions.Add(new()); grid.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        var glyph = new System.Windows.Shapes.Path { Data = Geometry.Parse(optional ? "M2,2H26V26H2Z M5,22L11,13 16,18 20,11 25,22 M7,7A2,2 0 1 0 11,7A2,2 0 1 0 7,7" : "M2,7H11L15,11H28V26H2Z"), StrokeThickness = 1.6, Width = 28, Height = 28, Stretch = Stretch.Uniform, VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Left };
        glyph.SetResourceReference(System.Windows.Shapes.Shape.StrokeProperty, "Muted"); grid.Children.Add(glyph);
        if (optional && !string.IsNullOrEmpty(selected))
        {
            try { var thumbnail = new Image { Source = AppWrap.Imaging.ImageAssets.Load(selected), Width = 34, Height = 48, Stretch = Stretch.Uniform, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Center, ToolTip = "Selected image preview" }; glyph.Visibility = Visibility.Collapsed; grid.Children.Add(thumbnail); }
            catch (Exception) { Error.SetResourceReference(TextBlock.ForegroundProperty, "Error"); Error.Text = "This picture could not be opened. Choose another image or use the default."; }
        }
        var path = Identify(new TextBox { Text = editable ? selected ?? "" : string.IsNullOrEmpty(selected) ? optional ? "Use the default, or pick a picture" : step == 0 ? "Choose a folder to get started" : "Choose where to save your package" : selected, IsReadOnly = !editable, Style = null, BorderThickness = new(0), Background = Brushes.Transparent, FontFamily = MonoFont, VerticalContentAlignment = VerticalAlignment.Center, ToolTip = editable ? "Type or paste a path, or use the button to browse" : selected, Padding = new(0, 8, 8, 8), Margin = new(0, 0, 12, 0) }, id);
        if (editable && commitPath != null) WirePathCommit(path, commitPath);
        path.SetResourceReference(Control.ForegroundProperty, "Text");
        Grid.SetColumn(path, 1); grid.Children.Add(path);
        var button = Identify(new Button { Content = optional ? "Choose image…" : step == 0 ? "Choose folder…" : "Save as…", MinWidth = 138, VerticalAlignment = VerticalAlignment.Center }, "Browse" + id);
        button.Click += (_, _) => choose(); Grid.SetColumn(button, 2); grid.Children.Add(button);
        var card = new Border { CornerRadius = new(4), Padding = compact ? new(14, 8, 12, 8) : new(14, 12, 12, 12), BorderThickness = new(1), Child = grid };
        card.SetResourceReference(Border.BackgroundProperty, "InputSurface"); card.SetResourceReference(Border.BorderBrushProperty, "Border"); panel.Children.Add(card);
        if (optional && !string.IsNullOrEmpty(selected))
        {
            var remove = Identify(new Button { Content = "Use default", MinHeight = 24, FontSize = 16, Padding = new(8, 2, 8, 2), HorizontalAlignment = HorizontalAlignment.Right, Margin = new(0, -4, 0, 4) }, "Clear" + id);
            remove.Click += (_, _) => { if (step == IconStep) icon = null; else sidebar = null; Render(); };
            var heading = new Grid(); heading.ColumnDefinitions.Add(new()); heading.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
            var currentLabel = panel.Children[0]; panel.Children.RemoveAt(0); heading.Children.Add(currentLabel); Grid.SetColumn(remove, 1); heading.Children.Add(remove); panel.Children.Insert(0, heading);
        }
    }

    private void Render()
    {
        CommitProfileViews(); RefreshProjectToolbar();
        ProjectToolbar.IsEnabled = !busy && !testBusy && !auditBusy && !scanning;
        Error.Text = ""; Details.Visibility = Visibility.Collapsed;
        var compactFinish = ActualHeight < 850 || step == FinishStep && UsesStandard && !busy && !finished;
        HeaderBar.Padding = compactFinish ? new Thickness(24, 8, 24, 8) : new Thickness(32, 16, 32, 16); Question.FontSize = compactFinish ? 24 : 28;
        Hint.Margin = compactFinish ? new(0, 6, 0, 8) : new(0, 8, 0, 16);
        Steps.Margin = compactFinish ? new(0, 8, 0, 10) : new(0, 8, 0, 18);
        BackButton.Visibility = !showingHome && !busy && !finished ? Visibility.Visible : Visibility.Collapsed;
        NextButton.Visibility = busy || finished ? Visibility.Collapsed : Visibility.Visible;
        NextButton.Content = step == TotalSteps - 1 ? "Review Complete Plan" : "Next";
        CancelButton.Content = planningCancellation != null ? "Cancel Plan" : testBusy ? "Cancel Test" : auditBusy ? (portabilizationLegacyAudit ? "Cancel Audit" : "Cancel") : finished ? "Close" : busy ? "Cancel Build" : "Exit";
        StepLabel.Text = finished ? IsPaf ? "PORTABLE APP FOLDER COMPILED — BEHAVIOR NOT TESTED" : "COMPILED — RUNTIME NOT TESTED" : busy ? "BUILDING YOUR PACKAGE" : $"STEP {step + 1} OF {TotalSteps}";
        StepTopic.Text = finished || busy ? "" : WorkflowStart.StepTitle(CurrentStep);
        var workspaceActive = !showingHome && CurrentStep == WorkflowStep.PortableSettings && configurePortable && !busy && !finished;
        HeaderBar.Visibility = workspaceActive ? Visibility.Collapsed : Visibility.Visible;
        QuestionBlock.Visibility = workspaceActive ? Visibility.Collapsed : Visibility.Visible;
        Steps.Visibility = Visibility.Visible; Steps.Maximum = TotalSteps; Steps.Value = step + 1; Steps.IsIndeterminate = busy;
        NextButton.IsDefault = !showingHome;
        RefreshTaskDeskShell();
        var panel = Panel();
        if (taskDeskUtility != null && !busy && !finished) { RenderDeskUtility(panel); return; }
        if (showingHome && !busy && !finished && !templateOpen && !auditPanelOpen && !testPanelOpen && !configOpen) { RenderHome(panel); return; }
        if (idePage != "Guided" && !busy && !finished) { RenderIdePage(panel); return; }
        if (auditPanelOpen) { RenderAuditPanel(panel); return; }
        if (testPanelOpen) { RenderTestPanel(panel); return; }
        if (finished) { Question.Text = IsBoth ? "Your packages are ready." : "Your package is ready."; Hint.Text = IsBoth ? "All selected outputs compiled from one snapshot. Runtime and lifecycle verification are separate." : IsPaf ? "The portable app folder includes its root launcher, development files and offline package recipe. Portability and lifecycle behavior require separate testing." : "Compilation completed. Installer execution and application behavior have not been verified by this build."; panel.Children.Add(Identify(new TextBox { Text = output, IsReadOnly = true, TextWrapping = TextWrapping.Wrap, FontFamily = MonoFont }, "FinishedOutput")); if (UsesPortable) { var testButton = Identify(new Button { Content = "Test package…", FontSize = 16, MinHeight = 36, Padding = new(12, 6, 12, 6), HorizontalAlignment = HorizontalAlignment.Left, Margin = new(0, 12, 0, 0) }, "TestPackageOpen"); testButton.Click += (_, _) => OpenTestPanel(); panel.Children.Add(testButton); } var records = SmallButton("Build Records And Hashes…", "BuildRecords"); records.Click += (_, _) => ShowDocumentDialog("Build Artifacts And Evidence", () => string.Join("\n", lastBuildResults.Select(r => r.OutputPath + "\nSHA-256: " + r.Sha256 + "\nBytes: " + r.Bytes + "\nReceipt: " + r.BuildRecordPath)), null); panel.Children.Add(records); var another = Identify(new Button { Content = "Package another app", FontSize = 16, MinHeight = 36, Padding = new(12, 6, 12, 6), HorizontalAlignment = HorizontalAlignment.Left, Margin = new(0, 12, 0, 0) }, "PackageAnother"); another.Click += (_, _) => ResetWizard(); panel.Children.Add(another); if (cleanupWarning != null) { Error.Text = "Your package is ready. Some temporary files could not be removed; see details."; Error.SetResourceReference(TextBlock.ForegroundProperty, "Warning"); DetailsText.Text = cleanupWarning; var recovery = SmallButton("Cleanup And Recovery…", "BuildRecovery"); recovery.Click += (_, _) => ShowDocumentDialog("Cleanup And Recovery", () => cleanupWarning ?? "", null); Details.Header = recovery; Details.Content = null; Details.Visibility = Visibility.Visible; } return; }
        if (busy) { Question.Text = "Wrapping your app…"; Hint.Text = "This can take a little while. Your original app stays where it is."; return; }
        if (configOpen && configWorkspace is not null) { RenderProjectConfig(panel); return; }
        if (templateOpen) { RenderTemplatePanel(panel); return; }
        switch (CurrentStep)
        {
            case WorkflowStep.Application:
                Question.Text = "Where is your application?";
                Hint.Text = CurrentIntent == WorkflowIntent.MakePortable ? "Choose a program folder, then configure which settings travel with it. Portability must be tested separately." : CurrentIntent == WorkflowIntent.PackageAlreadyPortable ? "Choose a program that is already portable. Its existing behavior is preserved unless you explicitly configure it." : "Choose the folder that contains your app and the files it needs.";
                RenderApplicationSource(panel);
                break;
            case WorkflowStep.Details:
                Question.Text = "What is your app called?"; Hint.Text = "Use the name and version people should see when they install it.";
                var information = new Grid(); information.ColumnDefinitions.Add(new() { Width = new GridLength(2, GridUnitType.Star) }); information.ColumnDefinitions.Add(new() { Width = new GridLength(1, GridUnitType.Star) });
                var namePanel = new StackPanel { Margin = new(0, 0, 16, 0) }; var versionPanel = new StackPanel(); Grid.SetColumn(versionPanel, 1);
                namePanel.Children.Add(Label("App name"));
                var appName = Identify(new TextBox { Text = name, MaxLength = 120 }, "AppName"); appName.TextChanged += (_, _) => { if (name != appName.Text) developerWebsite = ""; name = appName.Text; InvalidateOutputName(); }; namePanel.Children.Add(appName);
                versionPanel.Children.Add(Label("Version"));
                var appVersion = Identify(new TextBox { Text = version, MaxLength = 23 }, "AppVersion"); appVersion.TextChanged += (_, _) => { version = appVersion.Text; InvalidateOutputName(); }; versionPanel.Children.Add(appVersion);
                information.Children.Add(namePanel); information.Children.Add(versionPanel); panel.Children.Add(information);
                break;
            case WorkflowStep.Launch:
                Question.Text = "Which file launches the app?"; Hint.Text = "Choose the application people normally open.";
                if (Authoring.LaunchKind != ProjectLaunchKind.Application) { panel.Children.Add(Label("No source executable is required for this explicit component/profile target. Destination preflight does not prove the receiving application is closed.")); break; }
                try
                {
                    RenderExecutableChoices(panel);
                    if (executables.Count == 0) Error.Text = "We couldn’t find an application file in this folder. Go back and pick the folder containing your app’s .exe.";
                }
                catch (Exception ex) { ShowError(ex); }
                break;
            case WorkflowStep.PortableSettings:
                RenderPortableBehavior(panel); break;
            case WorkflowStep.Shortcuts:
                Question.Text = "Where should shortcuts go?"; Hint.Text = UsesStandard ? "Choose initial selections. The installing user can change them.\nThese choices apply only to the standard installer." : "Your package appears in the portable app menu.\nWindows shortcuts apply only to standard installers.";
                if (Authoring.LaunchKind != ProjectLaunchKind.Application) { panel.Children.Add(Label("Unsupported For This Target: This component has no selected source executable. Application shortcut choices are retained for the application target.")); break; }
                panel.Children.Add(Label("Shortcut defaults (optional)"));
                var menu = Identify(new CheckBox { Content = "Start Menu (optional)", IsChecked = startMenu, IsEnabled = UsesStandard }, "StartMenuShortcut"); menu.Checked += (_, _) => startMenu = true; menu.Unchecked += (_, _) => startMenu = false; panel.Children.Add(menu);
                var desk = Identify(new CheckBox { Content = "Desktop (optional)", IsChecked = desktop, IsEnabled = UsesStandard }, "DesktopShortcut"); desk.Checked += (_, _) => desktop = true; desk.Unchecked += (_, _) => desktop = false; panel.Children.Add(desk);
                break;
            case WorkflowStep.FinishOptions:
                RenderFinishOptions(panel); break;
            case WorkflowStep.Branding:
                RenderBranding(panel); break;
            default: RenderOutput(panel); break;
        }
        if (!busy && !scanning) NextButton.IsEnabled = true;
    }

    private async void BrowseSource()
    {
        if (NavigationBusy) return;
        var dialog = new OpenFolderDialog { Title = "Choose your application folder", Multiselect = false };
        if (dialog.ShowDialog(this) != true) return;
        await AcceptSourceAsync(dialog.FolderName);
    }

    /// <summary>
    /// Commits a typed/pasted source folder through the exact flow browsing
    /// uses. Blank text, or text naming the folder already chosen, is a
    /// no-op; anything else is attempted for real, so an invalid or missing
    /// folder surfaces the usual error instead of silently keeping the
    /// previous folder on screen.
    /// </summary>
    private void CommitSourceText(string text)
    {
        if (NavigationBusy) return;
        var folder = WizardPaths.NormalizePathText(text);
        if (WizardPaths.SamePath(folder, source)) { Authoring.RawFields.Remove("SourceDraft"); Authoring.RawFields.Remove("Invalid:Source"); Render(); return; }
        if (folder.Length == 0) { Authoring.RawFields["SourceDraft"] = text; Authoring.RawFields["Invalid:Source"] = "Choose an application folder."; InvalidateReviewedPlan(); Render(); return; }
        Authoring.RawFields["SourceDraft"] = text;
        _ = AcceptSourceAsync(folder);
    }

    private async Task<bool> AcceptSourceAsync(string folder)
    {
        if (NavigationBusy || !await ResolveUnsavedProjectAsync()) return false;
        try
        {
            Scanning(true);
            var pending = Authoring; var requested = pendingWorkflowIntent ?? CurrentIntent; var replacingSource = projectSession != null;
            var scanned = await Task.Run(() =>
            {
                InputRules.SafePath(folder); if (!Directory.Exists(folder)) throw new UserInputException("Choose an application folder that exists.");
                return (Session: ProjectSession.Open(folder), Executables: InputRules.Executables(folder), Saved: File.Exists(ProjectStore.PathFor(folder)));
            });
            projectSession = scanned.Session; source = projectSession.SourceRoot; executables = scanned.Executables; RestoreSessionViews();
            if (!scanned.Saved)
            {
                WorkflowStart.CarryPending(pending, Authoring);
                if (replacingSource && requested == WorkflowIntent.Setup) Authoring.RawFields[WorkflowStart.ReadinessKey] = "Unanswered";
                restoringSession = true;
                try { ComplexityPicker.SelectedIndex = Authoring.Complexity == ComplexityMode.Advanced ? 1 : 0; }
                finally { restoringSession = false; }
                SynchronizePortableChoice(); RestoreOutputForTarget(); step = 0; workflowConflict = null; pendingWorkflowIntent = null;
            }
            else if (pendingWorkflowIntent != null && (CurrentIntent != requested || !Authoring.Targets.SequenceEqual(pending.Targets)))
                workflowConflict = "This folder contains a saved project. Its saved outputs and drafts were restored. Use This Workflow explicitly to change its effective outputs.";
            else { workflowConflict = null; pendingWorkflowIntent = null; }
            showingHome = false; idePage = "Guided";
            if (executables.Count == 1 && string.IsNullOrWhiteSpace(executable)) executable = executables[0];
            Authoring.RawFields.Remove("SourceDraft"); Authoring.RawFields.Remove("Invalid:Source"); Render(); return true;
        }
        catch (Exception error) { Authoring.RawFields["SourceDraft"] = folder; Authoring.RawFields["Invalid:Source"] = error.Message; ShowError(error); return false; }
        finally { Scanning(false); }
    }
    private void BrowseImage(bool isIcon)
    {
        var dialog = new OpenFileDialog { Title = isIcon ? "Choose an app icon" : "Choose a sidebar image", Filter = "Pictures|*.png;*.ico;*.jpg;*.jpeg;*.bmp;*.gif;*.tif;*.tiff", CheckFileExists = true };
        if (dialog.ShowDialog(this) != true) return;
        try { _ = AppWrap.Imaging.ImageAssets.Load(dialog.FileName); if (isIcon) icon = dialog.FileName; else sidebar = dialog.FileName; Render(); }
        catch (Exception ex) { ShowError(ex); }
    }

    private void BrowseOutput()
    {
        if (FolderDestination)
        {
            var folder = new OpenFolderDialog { Title = IsPaf ? "Choose a destination for the portable app folder" : "Choose a folder for generated package names", InitialDirectory = outputFolder };
            if (folder.ShowDialog(this) == true) { RelocateGeneratedOutputs(folder.FolderName); output = ""; destinationChosen = true; Authoring.RawFields.Remove(InvalidOutputDraftKey); Authoring.RawFields.Remove(OutputDraftKey); CommitOutputChoices(); Render(); }
            return;
        }
        var dialog = new SaveFileDialog { Title = "Save your package", Filter = "Windows package|*.exe", DefaultExt = ".exe", AddExtension = true, OverwritePrompt = false,
            FileName = GeneratedName(Mode), InitialDirectory = outputFolder };
        if (dialog.ShowDialog(this) == true) { output = dialog.FileName; outputFolder = Path.GetDirectoryName(output)!; Authoring.OutputPaths[Mode] = output; Authoring.RawFields.Remove("Workflow.GeneratedOutput." + Mode); destinationChosen = true; Authoring.RawFields.Remove(InvalidOutputDraftKey); Authoring.RawFields.Remove(OutputDraftKey); CommitOutputChoices(); Render(); }
    }
    private async void NextClick(object sender, RoutedEventArgs e)
    {
        if (auditPanelOpen && !portabilizationLegacyAudit) { PortabilizationPrimaryAction(); return; }
        if (NavigationBusy || finished || showingHome) return;
        try
        {
            if (CurrentStep == WorkflowStep.Application)
            {
                if (Authoring.RawFields.TryGetValue("SourceDraft", out var draftSource) && !WizardPaths.SamePath(WizardPaths.NormalizePathText(draftSource), source))
                { if (!await AcceptSourceAsync(WizardPaths.NormalizePathText(draftSource))) return; }
                else if (projectSession == null && !await AcceptSourceAsync(source)) return;
                RequirePortableReadiness();
                if (Authoring.LaunchKind == ProjectLaunchKind.Application) { Scanning(true); try { executables = await Task.Run(() => InputRules.Executables(source)); if (executables.Count == 0) throw new UserInputException("We couldn’t find an application file. Pick the folder containing your app’s .exe."); } finally { Scanning(false); } }
            }
            if (CurrentStep == WorkflowStep.Details) { PackageNaming.ValidateName(name.Trim()); InputRules.PackageVersion(version); }
            if (CurrentStep == WorkflowStep.Launch && string.IsNullOrEmpty(executable)) throw new UserInputException("Choose the file that opens your app.");
            if (CurrentStep == WorkflowStep.PortableSettings) RequirePortableConfiguration();

            if (step == FinishStep && UsesStandard) StandardInstallerOptions.Normalize(CurrentStandardOptions);
            if (step < TotalSteps - 1) { step++; Render(); return; }
            if (!await BuildSelectionAsync()) return;
            Render(); if (closingAfterCancel) Close();
        }
        catch (OperationCanceledException) { Render(); Error.Text = "Build cancelled. Your original files and any existing package are unchanged."; if (closingAfterCancel) Close(); }
        catch (Exception ex) { Render(); ShowError(ex); if (closingAfterCancel) Close(); }
    }

    private void ShowError(Exception error)
    {
        Error.SetResourceReference(TextBlock.ForegroundProperty, "Error");
        Error.Text = error is OperationCanceledException ? "Cancelled — Review Cleanup And Retained Paths In Details." : error is UserInputException or BuildFailureException ? error.Message : error is UnauthorizedAccessException ? "AppWrap cannot write here. Move AppWrap to a writable folder and choose a location you can save to." : "AppWrap couldn’t finish this step. Check that the folder and files are available, then try again.";
        DetailsText.Text = error is BuildFailureException failure ? failure.Details : error.ToString();
        var cleanup = OperationCleanup.GetOutcome(error);
        if (cleanup != null) DetailsText.Text += "\nCleanup: " + cleanup.Status + "\n" + string.Join("\n", cleanup.RetainedPaths.Concat(cleanup.Warnings));
        if (error.Data["AppWrap.ProjectSaveRetained"] is IEnumerable<string> projectRetained) DetailsText.Text += "\nRetained Project Save Paths:\n" + string.Join("\n", projectRetained);
        var showDetails = SmallButton("Details And Recovery…", "ShowOperationDetails"); showDetails.Click += (_, _) => ShowDocumentDialog("Operation Details And Recovery", () => DetailsText.Text, null);
        Details.Header = showDetails; Details.Content = null;
        Details.Visibility = Visibility.Visible;
    }
    private void BackClick(object sender, RoutedEventArgs e) { if (NavigationBusy) return; if (step > 0) { step--; Render(); } else HomeClick(sender, e); }
    private void CancelClick(object sender, RoutedEventArgs e) { if (busy) cancellation?.Cancel(); else if (testBusy) testCancellation?.Cancel(); else if (auditBusy) auditCancellation?.Cancel(); else if (planningCancellation != null) planningCancellation.Cancel(); else Close(); }

    private void ThemeChanged(object sender, SelectionChangedEventArgs e)
    { if (ThemePicker.SelectedItem is string selected) { theme = selected; ThemeCatalog.Apply(theme, Application.Current.Resources); } }
    private sealed record SavedWindow(double Left, double Top, double Width, double Height, bool Maximized, string Theme = ThemeCatalog.DefaultName, PackageNamingStyle NamingStyle = PackageNamingStyle.NameVersionSetup);
    private void RestoreWindow()
    {
        try
        {
            var statePath = Path.Combine(StateDirectory, "window.json");
            InputRules.SafePath(statePath);
            if (new FileInfo(statePath).Length > 65536) return;
            var saved = JsonSerializer.Deserialize<SavedWindow>(File.ReadAllText(statePath));
            if (saved == null) return;
            theme = ThemeCatalog.Names.Contains(saved.Theme) ? saved.Theme : ThemeCatalog.DefaultName;
            namingStyle = Enum.IsDefined(saved.NamingStyle) ? saved.NamingStyle : PackageNamingStyle.NameVersionSetup;
            var restored = WindowPlacement.Clamp(new Rect(saved.Left, saved.Top, saved.Width, saved.Height), MinWidth, MinHeight);
            MinWidth = Math.Min(MinWidth, restored.Width); MinHeight = Math.Min(MinHeight, restored.Height);
            Width = restored.Width; Height = SystemParameters.WorkArea.Height; Left = restored.Left; Top = SystemParameters.WorkArea.Top;
            WindowStartupLocation = WindowStartupLocation.Manual;
            WindowState = System.Windows.WindowState.Maximized;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException or ArgumentException or UserInputException) { }
    }
    private bool closingApproved, closingWorkflow;
    private async void OnClosing(object? sender, CancelEventArgs e)
    {
        if (closingApproved) return;
        if (closingWorkflow) { e.Cancel = true; return; }
        if (busy || testBusy || auditBusy || scanning) { e.Cancel = true; closingAfterCancel = true; cancellation?.Cancel(); testCancellation?.Cancel(); auditCancellation?.Cancel(); planningCancellation?.Cancel(); return; }
        e.Cancel = true;
        closingWorkflow = true;
        try { if (!await ResolveUnsavedProjectAsync()) { closingWorkflow = false; closingAfterCancel = false; return; } } catch (Exception error) { closingWorkflow = false; closingAfterCancel = false; ShowError(error); return; }
        IsEnabled = false;
        try
        {
            InputRules.SafePath(Path.Combine(StateDirectory, "window.json"));
            Directory.CreateDirectory(StateDirectory);
            var bounds = RestoreBounds;
            var saved = new SavedWindow(bounds.Left, bounds.Top, bounds.Width, bounds.Height, WindowState == System.Windows.WindowState.Maximized, theme, namingStyle);
            var temporary = Path.Combine(StateDirectory, "window-" + Guid.NewGuid().ToString("N") + ".tmp");
            File.WriteAllText(temporary, JsonSerializer.Serialize(saved));
            File.Move(temporary, Path.Combine(StateDirectory, "window.json"), overwrite: true);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or UserInputException) { }
        try { await activityLogTail.WaitAsync(TimeSpan.FromSeconds(2)); } catch (Exception) { }
        brandingPreviewCancellation?.Cancel();
        try { await Task.WhenAll(brandingPreviewTasks).WaitAsync(TimeSpan.FromSeconds(10)); } catch (Exception error) when (error is TimeoutException or OperationCanceledException) { AddActivity("Preview Cleanup Incomplete", Path.Combine(StateDirectory, "Previews")); }
        closingApproved = true; closingWorkflow = false;
        // Clean sessions may complete every await synchronously; let the first Closing event unwind.
        _ = Dispatcher.BeginInvoke(new Action(Close));
    }
}
