using System.Windows;
using System.Windows.Controls;
using AppWrap.Core;

namespace AppWrap.Gui;

public partial class MainWindow
{
    private void RenderPortabilizationOptions(StackPanel panel)
    {
        portabilizationOptionsPage = Math.Clamp(portabilizationOptionsPage, 0, 3);
        StepTopic.Text = "Advanced options " + (portabilizationOptionsPage + 1) + " of 4";
        Hint.Text = "Optional overrides remain drafts across modes. Empty values use the detected safe plan.";
        PortabilizationColumns(panel, out var left, out var right);
        void Field(StackPanel column, string label, string key, string fallback = "")
        {
            column.Children.Add(PortabilizationText(label, "Portabilization" + key + "Label", 26));
            var input = Identify(new TextBox { Text = PortabilizationDraft(key, fallback), FontSize = 18, MinHeight = 36, Padding = new(6, 3, 6, 3), Margin = new(0, 0, 0, 5), MaxLength = key == "Arguments" ? 32768 : 4096 }, "Portabilization" + key);
            input.TextChanged += (_, _) => SetPortabilizationDraft(key, input.Text); column.Children.Add(input);
        }
        switch (portabilizationOptionsPage)
        {
            case 0:
                Field(left, "Launch executable (relative, optional)", "Launch");
                Field(left, "Local recipe JSON (optional)", "Recipe");
                left.Children.Add(PortabilizationText("Output format", "PortabilizationTargetLabel", 26));
                var target = Identify(new ComboBox { ItemsSource = new[] { "Portable app folder", "PortableApps.com installer" }, FontSize = 18, MinHeight = 34, SelectedIndex = PortabilizationDraft("Target", "paf") == "portable" ? 1 : 0 }, "PortabilizationTarget");
                target.SelectionChanged += (_, _) => SetPortabilizationDraft("Target", target.SelectedIndex == 1 ? "portable" : "paf"); left.Children.Add(target);
                Field(right, "Documented installer arguments (JSON array)", "Arguments");
                right.Children.Add(PortabilizationText("Exact strings run only in the owned box. Recipe also supports documented native configuration and exact value rules; backend validation is mandatory.", "PortabilizationArgumentScope", 66));
                var keep = Identify(new CheckBox { Content = "Keep successful recovery evidence", FontSize = 18, IsChecked = PortabilizationDraft("KeepScratch") == "true", Margin = new(0, 4, 0, 5) }, "PortabilizationKeepScratch");
                keep.Checked += (_, _) => SetPortabilizationDraft("KeepScratch", "true"); keep.Unchecked += (_, _) => SetPortabilizationDraft("KeepScratch", "false"); right.Children.Add(keep);
                PortabilizationAction(right, "Separate Expert Audit…", "PortabilizationExpertAudit", () => { portabilizationLegacyAudit = true; Render(); });
                break;
            case 1:
                Field(left, "App name override (optional)", "Name", projectSession?.Project.Name ?? ""); Field(left, "Version override (optional)", "Version", projectSession?.Authoring.AppVersion ?? "");
                Field(right, "Publisher override (optional)", "Publisher");
                right.Children.Add(PortabilizationText("Unknown optional metadata stays empty. Explicit overrides win over detected metadata.", "PortabilizationMetadataScope", 88));
                right.Children.Add(PortabilizationText("Review and edit generated PAL rules by opening the saved result project. Existing manual project drafts are preserved.", "PortabilizationRuleScope", 88));
                break;
            case 2:
                Field(left, "Installer limit (seconds)", "InstallSeconds", "300"); Field(left, "Exercise limit (seconds)", "ExerciseSeconds", "30"); Field(left, "Total limit (seconds)", "TotalSeconds", "1200");
                Field(right, "Capture limit (MiB)", "CaptureMiB", "8192"); Field(right, "Maximum captured files", "MaxFiles", "50000"); Field(right, "Maximum path depth", "MaxDepth", "32");
                break;
            default:
                Field(left, "Source limit (MiB)", "SourceMiB", "4096"); Field(left, "Maximum registry keys", "MaxKeys", "10000"); Field(left, "Maximum registry values", "MaxValues", "100000");
                Field(right, "Expected source SHA-256 (optional)", "SourceSha256");
                right.Children.Add(PortabilizationText("Bounds apply to owned observation and capture. A budget limit or missing coverage yields an explicit incomplete result.", "PortabilizationBudgetScope", 110));
                right.Children.Add(PortabilizationText("No credentials are seeded and no host execution fallback is enabled by these options.", "PortabilizationIsolationScope", 88));
                break;
        }
        var pager = new WrapPanel { Margin = new(0, 5, 0, 0) };
        if (portabilizationOptionsPage > 0) PortabilizationAction(pager, "Previous Options", "PortabilizationOptionsPrevious", () => { portabilizationOptionsPage--; Render(); });
        if (portabilizationOptionsPage < 3) PortabilizationAction(pager, "More Options", "PortabilizationOptionsNext", () => { portabilizationOptionsPage++; Render(); });
        PortabilizationAction(pager, "Source And Plan", "PortabilizationOptionsDone", () => { portabilizationOptionsOpen = false; Render(); });
        panel.Children.Add(pager);
    }
}
