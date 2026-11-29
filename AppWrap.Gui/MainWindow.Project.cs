using System.IO;
using System.Windows;
using System.Windows.Controls;
using AppWrap.Core;
using AppWrap.Core.Projects;
using AppWrap.Core.PortableProfiles;
using AppWrap.Core.Wizard;
using Microsoft.Win32;

namespace AppWrap.Gui;
public partial class MainWindow
{
    private ProjectSession? projectSession;
    private bool restoringSession;
    private sealed record LoadedProject(PafProject Project, bool Inferred);
    private LoadedProject? loadedProject;
    private static LoadedProject LoadProject(string folder, string? template = null)
    { var project = ProjectStore.LoadOrInfer(folder, out var inferred, template); return new(project, inferred); }
    private ProjectAuthoring Authoring => projectSession?.Authoring ?? transientAuthoring;
    private readonly ProjectAuthoring transientAuthoring = new();
    private void ApplyLoadedProject(LoadedProject loaded)
    {
        projectSession = ProjectSession.Open(source); loadedProject = new(projectSession.Project, loaded.Inferred); RestoreSessionViews();
    }
    private void RestoreSessionViews()
    {
        if (projectSession == null) return;
        restoringSession = true;
        source = projectSession.SourceRoot; loadedProject = new(projectSession.Project, false);
        if (string.IsNullOrWhiteSpace(name)) name = Path.GetFileName(Path.TrimEndingDirectorySeparator(source));
        // Inferred conventional icons are applied too: session image properties are canonical.
        if (Authoring.PortableProfileJson is { Length: > 0 } json) profileState.ImportProfileText(json); else profileState.Reset();
        foreach (var kind in ProfileEditableDocuments)
        {
            var path = ProfileDocumentPath(kind); var draft = projectSession.Documents.FirstOrDefault(d => d.RelativePath.Equals(path, StringComparison.OrdinalIgnoreCase));
            if (draft != null) profileState.SetDocumentText(kind, draft.Text);
        }
        profileState.SetMode(Authoring.PortableExecutionKind); configurePortable = Authoring.PortableExecutionKind == PortableExecutionKind.Pal;
        if (Enum.TryParse<PackageNamingStyle>(Authoring.NamingStyle, out var savedNaming)) namingStyle = savedNaming;
        if (Authoring.RawFields.TryGetValue("OutputFolder", out var folderDraft)) outputFolder = folderDraft;
        ComplexityPicker.SelectedIndex = Authoring.Complexity == ComplexityMode.Advanced ? 1 : 0;
        RestoreOutputForTarget(); configWorkspace = null; restoringSession = false;
    }
    private static readonly PortableDocumentKind[] ProfileEditableDocuments = [PortableDocumentKind.Launcher, PortableDocumentKind.Installer, PortableDocumentKind.Metadata, PortableDocumentKind.UserOverrides];
    private string ProfileDocumentPath(PortableDocumentKind kind) => kind switch
    {
        PortableDocumentKind.Metadata => Authoring.PackageKind == PortablePackageKind.Application ? PafLayout.AppInfoPath : "App/AppInfo/plugininstaller.ini",
        PortableDocumentKind.Installer => PafLayout.InstallerIniPath,
        PortableDocumentKind.UserOverrides => "Other/Source/AppWrapUserOverrides.ini",
        _ => projectSession?.Documents.FirstOrDefault(d => d.RelativePath.StartsWith(PafLayout.LauncherDirectory + "/", StringComparison.OrdinalIgnoreCase) && d.RelativePath.EndsWith(".ini", StringComparison.OrdinalIgnoreCase))?.RelativePath ?? PafLayout.LauncherIniPath("AppWrapLauncher")
    };
    private void UpdateSessionDocument(string path, string language, string text)
    {
        if (projectSession == null) return;
        var document = projectSession.Documents.FirstOrDefault(d => d.RelativePath.Equals(path, StringComparison.OrdinalIgnoreCase));
        document ??= projectSession.AddDocument(path, path, language); document.Text = text; InvalidateReviewedPlan();
    }
    private bool profileViewDirty;
    private void CommitProfileViews()
    {
        if (projectSession == null || restoringSession || !profileViewDirty) return;
        Authoring.PortableProfileJson = profileState.ExportProfileText(); Authoring.PortableExecutionKind = profileState.Mode; profileViewDirty = false;
    }
    private void CommitOutputChoices()
    {
        if (restoringSession) return;
        Authoring.RawFields["OutputFolder"] = outputFolder; Authoring.RawFields["OutputDraft"] = output;
        try
        {
        if (destinationChosen)
            foreach (var mode in ActiveTargets)
                if (!Authoring.OutputPaths.TryGetValue(mode, out var path) || string.IsNullOrWhiteSpace(path))
                { var generated = DefaultTargetPath(mode, outputFolder); Authoring.OutputPaths[mode] = generated; Authoring.RawFields["Workflow.GeneratedOutput." + mode] = generated; }
        Authoring.RawFields.Remove("Invalid:Output");
        } catch (Exception error) when (error is UserInputException or ArgumentException) { Authoring.RawFields["Invalid:Output"] = error.Message; }
        Authoring.NamingStyle = namingStyle.ToString();
    }
    private void RestoreOutputForTarget()
    {
        if (Authoring.OutputPaths.TryGetValue(Mode, out var chosen))
        {
            output = IsPaf ? "" : chosen; destinationChosen = true;
            try { if (Path.GetDirectoryName(chosen) is { Length: > 0 } folder) outputFolder = folder; }
            catch (Exception error) when (error is ArgumentException or NotSupportedException)
            { Authoring.RawFields[OutputDraftKey] = chosen; Authoring.RawFields[InvalidOutputDraftKey] = error.Message; }
        }
        else { output = ""; destinationChosen = false; }
    }
    private async Task<bool> ResolveUnsavedProjectAsync()
    {
        CommitProfileViews();
        if (projectSession == null) return true;
        Scanning(true); bool dirty; try { dirty = await Task.Run(() => projectSession.HasUnsavedChanges); } finally { Scanning(false); }
        if (!dirty) return true;
        var result = MessageBox.Show(this, "Save the complete project and all document drafts before leaving?\nYes: Save · No: Discard · Cancel: Keep Editing", "Unsaved Project", MessageBoxButton.YesNoCancel, MessageBoxImage.Question, MessageBoxResult.Cancel);
        if (result == MessageBoxResult.Cancel) return false;
        if (result == MessageBoxResult.No) { projectSession.DiscardChanges(); RestoreSessionViews(); return true; }
        return await SaveCurrentProjectAsync(false);
    }
    private async Task<bool> SaveCurrentProjectAsync(bool saveAs)
    {
        if (projectSession == null) { Error.Text = "Choose an application folder or open a project first."; return false; }
        try
        {
            CommitProfileViews(); CommitOutputChoices();
            if (saveAs || !File.Exists(projectSession.ProjectFilePath))
            {
                var dialog = new SaveFileDialog { Title = "Save Complete AppWrap Project", Filter = "AppWrap Project|*.appwrap.json|JSON|*.json", FileName = "appwrap.project.json", OverwritePrompt = true };
                if (dialog.ShowDialog(this) != true) return false;
                Scanning(true); try { await Task.Run(() => projectSession.SaveAs(dialog.FileName, overwriteExisting: true)); } finally { Scanning(false); }
            }
            else { Scanning(true); try { await Task.Run(projectSession.Save); } finally { Scanning(false); } }
            AddActivity("Project Saved", projectSession.ProjectFilePath); return true;
        }
        catch (Exception error) { ShowError(error); return false; }
    }
    private async void OpenProjectFile()
    {
        if (busy || scanning || testBusy || auditBusy || !await ResolveUnsavedProjectAsync()) return;
        var dialog = new OpenFileDialog { Title = "Open AppWrap Project", Filter = "AppWrap Project|*.json", CheckFileExists = true };
        if (dialog.ShowDialog(this) != true) return;
        try { Scanning(true); projectSession = await Task.Run(() => ProjectSession.OpenFile(dialog.FileName)); RestoreSessionViews(); executables = await Task.Run(() => InputRules.Executables(source)); pendingWorkflowIntent = null; workflowConflict = null; showingHome = false; idePage = "Guided"; Render(); }
        catch (Exception error) { ShowError(error); } finally { Scanning(false); if (closingAfterCancel) Close(); }
    }
    private Task<string?> SaveProjectBeforeBuildAsync() { CommitProfileViews(); CommitOutputChoices(); return Task.FromResult<string?>(null); }
    private Task<string?> RecordProjectBuildAsync(IEnumerable<OutputMode> modes)
    {
        if (projectSession != null) foreach (var mode in modes) projectSession.Project.BuildModeHistory.Add(new(mode.ToString(), DateTimeOffset.UtcNow));
        return Task.FromResult<string?>(null);
    }
}
