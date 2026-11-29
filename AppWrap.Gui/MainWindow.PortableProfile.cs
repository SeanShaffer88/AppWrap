using System.IO;
using System.Windows;
using System.Windows.Controls;
using AppWrap.Core.PortableProfiles;
using AppWrap.Core.Projects;
using AppWrap.Core.Wizard;
using Microsoft.Win32;

namespace AppWrap.Gui;
public partial class MainWindow
{
    private readonly ProfileWorkspaceState profileState = new();
    private bool configurePortable;
    private ProfileCategory profileCategory = ProfileCategory.OverviewLaunch;
    private int profilePageIndex;
    private string? profileSelectedRowId;
    private PortableDocumentKind profileTextKind = PortableDocumentKind.Launcher;
    private Button SmallButton(string content, string id)
    { return Identify(new Button { Content = content, FontSize = 16, MinHeight = 38, Padding = new(10, 4, 10, 4), Margin = new(0, 0, 6, 4) }, id); }
    private void RestoreProfileDocuments()
    {
        if (projectSession == null) return;
        foreach (var kind in ProfileEditableDocuments)
        {
            var draft = projectSession.Documents.FirstOrDefault(d => d.RelativePath.Equals(ProfileDocumentPath(kind), StringComparison.OrdinalIgnoreCase));
            if (draft != null) profileState.SetDocumentText(kind, draft.Text);
        }
        profileViewDirty = true; InvalidateReviewedPlan();
    }
    private void StoreProfileDocument(PortableDocumentKind kind, string text)
    { profileState.SetDocumentText(kind, text); UpdateSessionDocument(ProfileDocumentPath(kind), "ini", text); profileViewDirty = true; }
    private void RenderPortableBehavior(StackPanel panel)
    {
        Question.Text = "Portable Settings And Cleanup"; Hint.Text = "Already Portable Keeps The Supplied Behavior. Configure Moves Explicitly Selected Settings And Restores Reviewed Existing Computer Data.";
        var readiness = WorkflowStart.Readiness(Authoring);
        var mode = new ComboBox { ItemsSource = new[] { "Use existing portable behavior", "Configure portable settings and cleanup" }, SelectedIndex = readiness == null ? -1 : configurePortable ? 1 : 0 };
        mode.SelectionChanged += (_, _) => { if (mode.SelectedIndex >= 0) SetPortableReadiness(mode.SelectedIndex == 1 ? PortableReadiness.Configure : PortableReadiness.AlreadyPortable); }; panel.Children.Add(mode);
        if (!configurePortable) { panel.Children.Add(Label("Use existing portable behavior skips configured redirection. It does not make a nonportable program portable. Inactive profile drafts remain in the complete project.")); return; }
        var availableCategories = ProfileWorkspaceState.Categories.Where(c => Authoring.Complexity == ComplexityMode.Advanced || c.Category is not (ProfileCategory.ConfigurationText or ProfileCategory.TrustedExtensions)).ToArray();
        if (!availableCategories.Any(c => c.Category == profileCategory)) profileCategory = ProfileCategory.OverviewLaunch;
        var categories = new ComboBox { ItemsSource = availableCategories, DisplayMemberPath = "Title", SelectedItem = ProfileWorkspaceState.Categories.Single(c => c.Category == profileCategory) };
        categories.SelectionChanged += (_, _) => { if (categories.SelectedItem is ProfileCategoryInfo selected) { profileCategory = selected.Category; profilePageIndex = 0; Render(); } }; panel.Children.Add(categories);
        if (profileCategory == ProfileCategory.ConfigurationText)
        {
            var selection = new ComboBox { ItemsSource = ProfileEditableDocuments, SelectedItem = profileTextKind };
            selection.SelectionChanged += (_, _) => { if (selection.SelectedItem is PortableDocumentKind selected) { profileTextKind = selected; Render(); } }; panel.Children.Add(selection);
            panel.Children.Add(new PagedTextEditor(() => profileState.GetDocumentText(profileTextKind), text => StoreProfileDocument(profileTextKind, text))); return;
        }
        var actions = new WrapPanel(); var fresh = SmallButton("New Profile", "ProfileNew"); fresh.Click += (_, _) => { Authoring.RawFields["PreviousPortableProfile"] = profileState.ExportProfileText(); projectSession?.RevokeRuntimeApprovals(); profileState.NewProfile(); configurePortable = true; StoreAllProfileDocuments(); Render(); }; actions.Children.Add(fresh); var load = SmallButton("Import Profile…", "ProfileLoad"); load.Click += (_, _) => LoadProfileFile(); var save = SmallButton("Export Profile…", "ProfileSave"); save.Click += (_, _) => SaveProfileFile(); actions.Children.Add(load); actions.Children.Add(save);
        if (profileCategory == ProfileCategory.TrustedExtensions) { var assets = SmallButton("Declare Source Asset…", "ProfileAssetAdd"); assets.Click += (_, _) => AddProfileSourceAsset(); actions.Children.Add(assets); var review = SmallButton("Review Runtime Sources…", "ProfileSourceReview"); review.Click += (_, _) => { configTab = ConfigTab.CustomCode; OpenProjectConfig(); }; actions.Children.Add(review); panel.Children.Add(actions); panel.Children.Add(Label("Imports never grant trust. Review exact current source in Project Documents; unsupported compile-time constructs remain export-only.")); return; }
        var presets = ProfileWorkspaceState.Presets.Where(p => p.Category == profileCategory).ToArray();
        var presetChoice = new ComboBox { ItemsSource = presets, DisplayMemberPath = "Label", Width = 360, FontSize = 16, MinHeight = 38 };
        actions.Children.Add(presetChoice); var add = SmallButton("Add Guided Preset", "ProfileAddPreset");
        add.Click += (_, _) => { if (presetChoice.SelectedItem is ProfileRulePreset selected) { if (selected.CreatesFileWriteSection) profileState.AddFileWriteRule(); else profileState.AddEntry(selected.Document, selected.Section, selected.Key, selected.Value); StoreAllProfileDocuments(); Render(); } }; actions.Children.Add(add); panel.Children.Add(actions);
        if (profileState.HasForceCleanupEntries)
        {
            var forceReview = SmallButton("Review Destructive Force Cleanup…", "ReviewForceCleanup");
            forceReview.Click += (_, _) => { profileViewDirty = true; CommitProfileViews(); ReviewSource(new("profile", "profile", "json", Authoring.PortableProfileJson ?? ""), "ForceCleanup"); };
            panel.Children.Add(forceReview);
        }
        var page = profileState.Page(profileCategory, profilePageIndex, UiRowsPerPage);
        foreach (var row in page.Rows)
        {
            var select = SmallButton($"[{row.Section}] {row.Key} = {row.Value} · {row.Status}", "ProfileRule" + row.Id);
            var rowText = $"[{row.Section}] {row.Key} = {row.Value} · {row.Status}"; select.Content = new TextBlock { Text = rowText.Length > 180 ? rowText[..180] + "…" : rowText, TextTrimming = TextTrimming.CharacterEllipsis, TextWrapping = TextWrapping.NoWrap };
            select.HorizontalContentAlignment = HorizontalAlignment.Left; select.Click += (_, _) => EditProfileRule(row); panel.Children.Add(select);
        }
        var paging = new WrapPanel(); var previous = SmallButton("Previous Rules", "ProfilePrevPage"); previous.Click += (_, _) => { profilePageIndex = Math.Max(0, profilePageIndex - 1); Render(); }; var next = SmallButton("Next Rules", "ProfileNextPage"); next.Click += (_, _) => { profilePageIndex = Math.Min(page.PageCount - 1, profilePageIndex + 1); Render(); }; paging.Children.Add(previous); paging.Children.Add(next); panel.Children.Add(paging);
        if (Authoring.Complexity == ComplexityMode.Advanced)
        {
            var exact = SmallButton("Edit Exact Configuration…", "ProfileExactText"); exact.Click += (_, _) => { profileCategory = ProfileCategory.ConfigurationText; Render(); }; panel.Children.Add(exact);
        }
    }    private void StoreAllProfileDocuments()
    { foreach (var kind in ProfileEditableDocuments) UpdateSessionDocument(ProfileDocumentPath(kind), "ini", profileState.GetDocumentText(kind)); profileViewDirty = true; CommitProfileViews(); }
    private void EditProfileRule(ProfileRuleRow row)
    {
        profileSelectedRowId = row.Id;
        var dialog = new Window { Owner = this, Title = "Portable Rule · " + row.Status, Width = Math.Min(900, SystemParameters.WorkArea.Width), Height = Math.Min(580, SystemParameters.WorkArea.Height), FontSize = 18, Background = Background, Foreground = Foreground, ResizeMode = ResizeMode.NoResize, WindowStartupLocation = WindowStartupLocation.CenterOwner };
        dialog.Closed += (_, _) =>
        {
            // Row ids include the editable key. Keep any invalid field draft
            // attached to the renamed row when X closes the editor too.
            var currentId = profileSelectedRowId ?? row.Id;
            if (currentId == row.Id) return;
            foreach (var field in new[] { "Key", "Value" })
            foreach (var prefix in new[] { "Profile:", "Invalid:Profile:" })
            {
                var previous = prefix + row.Id + ":" + field;
                if (!Authoring.RawFields.Remove(previous, out var draft)) continue;
                Authoring.RawFields[prefix + currentId + ":" + field] = draft;
            }
            Render(); // Refresh the renamed row label and its button identity after every close route, including X.
        };
        var panel = new StackPanel { Margin = new(20) }; panel.Children.Add(Label(row.StatusNote));
        TextField(panel, "Exact Key", row.Key, text =>
        {
            if (!row.CanEditKey) return;
            profileSelectedRowId = profileState.UpdateRowKey(profileSelectedRowId ?? row.Id, text);
            // Keep the same parsed rule identity while immediately updating its
            // canonical draft; every close path, including X, now keeps the key.
            UpdateSessionDocument(ProfileDocumentPath(row.Document), "ini", profileState.GetDocumentText(row.Document));
            profileViewDirty = true;
        }, readOnly: !row.CanEditKey, draftKey: "Profile:" + row.Id + ":Key");
        TextField(panel, "Value (Optional Where Supported)", row.Value, text => { profileState.UpdateRowValue(profileSelectedRowId ?? row.Id, text); StoreAllProfileDocuments(); }, draftKey: "Profile:" + row.Id + ":Value");
        var rowActions = new WrapPanel();
        var remove = SmallButton("Remove Rule", "ProfileRemoveRule"); remove.IsEnabled = row.CanRemove; remove.Click += (_, _) => { profileState.RemoveRow(profileSelectedRowId ?? row.Id); StoreAllProfileDocuments(); dialog.Close(); Render(); };
        var up = SmallButton("Move Up", "ProfileRowUp"); up.IsEnabled = row.CanReorder; up.Click += (_, _) => { profileState.MoveRow(profileSelectedRowId ?? row.Id, -1); StoreAllProfileDocuments(); dialog.Close(); Render(); };
        var down = SmallButton("Move Down", "ProfileRowDown"); down.IsEnabled = row.CanReorder; down.Click += (_, _) => { profileState.MoveRow(profileSelectedRowId ?? row.Id, 1); StoreAllProfileDocuments(); dialog.Close(); Render(); }; rowActions.Children.Add(remove); rowActions.Children.Add(up); rowActions.Children.Add(down); panel.Children.Add(rowActions);
        var done = SmallButton("Done — Draft Kept", "RuleDone"); done.Click += (_, _) => { StoreAllProfileDocuments(); dialog.Close(); Render(); }; panel.Children.Add(done); dialog.Content = panel; StyleOwnedWindow(dialog); dialog.ShowDialog();
    }
    private void AddProfileSourceAsset()
    {
        var picker = new OpenFileDialog { Title = "Declare A Local Runtime Source Asset", Filter = "NSIS Runtime Source|*.nsh", CheckFileExists = true };
        if (picker.ShowDialog(this) != true || projectSession == null) return;
        try
        {
            AppWrap.Core.InputRules.SafePath(picker.FileName);
            if (!AppWrap.Core.InputRules.IsWithin(picker.FileName, source) || new FileInfo(picker.FileName).Length > 1_000_000) throw new AppWrap.Core.UserInputException("Choose a source asset inside the project source, no larger than 1 MB.");
            var relative = Path.GetRelativePath(source, picker.FileName).Replace('\\', '/'); var text = File.ReadAllText(picker.FileName);
            var hash = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(text)));
            const string purpose = "source-include"; profileState.AddExtension(relative, hash, purpose);
            UpdateSessionDocument(relative, "nsh", text); profileViewDirty = true; CommitProfileViews();
            ReviewSource(new(relative, relative, "nsh", text), purpose); Render();
        }
        catch (Exception error) { ShowError(error); }
    }
    private void LoadProfileFile()
    {
        var dialog = new OpenFileDialog { Filter = "Portable Profile|*.json", CheckFileExists = true };
        if (dialog.ShowDialog(this) != true) return;
        try { AppWrap.Core.InputRules.SafePath(dialog.FileName); if (new FileInfo(dialog.FileName).Length > 4_000_000) throw new AppWrap.Core.UserInputException("Choose a profile smaller than 4 MB."); projectSession?.RevokeRuntimeApprovals(); InvalidateReviewedPlan(); profileState.ImportProfileText(File.ReadAllText(dialog.FileName)); configurePortable = true; StoreAllProfileDocuments(); Render(); }
        catch (Exception error) { ShowError(error); }
    }
    private void SaveProfileFile()
    {
        var dialog = new SaveFileDialog { Filter = "Portable Profile|*.json", FileName = "portable-profile.json" };
        if (dialog.ShowDialog(this) != true) return;
        try { AppWrap.Core.InputRules.SafePath(dialog.FileName); File.WriteAllText(dialog.FileName, profileState.ExportProfileText()); } catch (Exception error) { ShowError(error); }
    }
}
