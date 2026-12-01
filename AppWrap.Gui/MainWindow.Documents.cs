using System.IO;
using System.Windows;
using System.Windows.Controls;
using AppWrap.Core.Projects;
using Microsoft.Win32;

namespace AppWrap.Gui;
public partial class MainWindow
{
    private async void BrowseProjectDrafts()
    {
        if (projectSession == null) return;
        try { Scanning(true); await Task.Run(projectSession.DiscoverSourceIncludes); }
        catch (Exception error) { ShowError(error); return; }
        finally { Scanning(false); }
        var window = new Window { Owner = this, Title = "All Canonical Project Drafts", Width = Math.Min(1050, SystemParameters.WorkArea.Width), Height = Math.Min(650, SystemParameters.WorkArea.Height), Background = Background, Foreground = Foreground, FontSize = 18, ResizeMode = ResizeMode.NoResize, WindowStartupLocation = WindowStartupLocation.CenterOwner };
        var root = new StackPanel { Margin = new(20) }; var search = new TextBox { ToolTip = "Filter exact project-relative paths" }; root.Children.Add(search); var rows = new StackPanel(); root.Children.Add(rows); int page = 0;
        void Draw()
        {
            rows.Children.Clear(); var matches = projectSession.Documents.Where(d => d.RelativePath.Contains(search.Text, StringComparison.OrdinalIgnoreCase)).OrderBy(d => d.RelativePath, StringComparer.OrdinalIgnoreCase).ToArray();
            foreach (var document in matches.Skip(page * 5).Take(5))
            {
                var captured = document; var row = new WrapPanel(); row.Children.Add(new TextBlock { Text = captured.RelativePath + (captured.IsDirty ? " · Updated Source" : ""), ToolTip = captured.RelativePath, MaxWidth = 800, MaxHeight = 44, TextTrimming = TextTrimming.CharacterEllipsis, TextWrapping = TextWrapping.NoWrap });
                var edit = SmallButton(Authoring.Complexity == ComplexityMode.Advanced ? "Edit Draft…" : "View…", "OpenDraft"); edit.Click += (_, _) => ShowDocumentDialog(captured.RelativePath, () => captured.Text, Authoring.Complexity == ComplexityMode.Advanced ? text => { captured.Text = text; InvalidateReviewedPlan(); RestoreProfileDocuments(); } : null); row.Children.Add(edit);
                var review = SmallButton("Review Updated Source…", "ReviewDraft"); review.Click += (_, _) => ReviewSource(new(captured.Id, captured.RelativePath, captured.Language, captured.Text), captured.RelativePath == PafLayout.LauncherCustomPath ? "launcher" : captured.RelativePath == PafLayout.InstallerCustomPath ? "installer" : "source-include"); row.Children.Add(review);
                var export = SmallButton("Export Source…", "ExportDraft"); export.Click += async (_, _) =>
                {
                    var target = new SaveFileDialog { Title = "Export This Draft Explicitly", FileName = Path.GetFileName(captured.RelativePath), OverwritePrompt = true };
                    if (target.ShowDialog(window) != true) return;
                    try { var text = captured.Text; await Task.Run(() => { AppWrap.Core.InputRules.SafePath(target.FileName); File.WriteAllText(target.FileName, text); }); }
                    catch (Exception error) { ShowError(error); }
                }; row.Children.Add(export); rows.Children.Add(row);
            }
            var pager = new WrapPanel(); var previous = SmallButton("Previous Drafts", "DraftsPrevious"); previous.Click += (_, _) => { page = Math.Max(0, page - 1); Draw(); }; var next = SmallButton("Next Drafts", "DraftsNext"); next.Click += (_, _) => { page = Math.Min(Math.Max(0, (matches.Length - 1) / 5), page + 1); Draw(); }; var done = SmallButton("Done — Drafts Kept", "DraftsDone"); done.Click += (_, _) => window.Close(); pager.Children.Add(previous); pager.Children.Add(next); pager.Children.Add(done); rows.Children.Add(pager);
        }
        search.TextChanged += (_, _) => { page = 0; Draw(); }; Draw(); window.Content = root; StyleOwnedWindow(window); window.ShowDialog();
    }
}
