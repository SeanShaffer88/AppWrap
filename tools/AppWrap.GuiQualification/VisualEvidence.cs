using System.Collections;
using System.Globalization;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Documents;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace AppWrap.GuiQualification;
internal static class VisualEvidence
{
    public static IEnumerable<DependencyObject> Nodes(FrameworkElement root)
    {
        var seen = new HashSet<DependencyObject>(ReferenceEqualityComparer.Instance);
        var pending = new Stack<(DependencyObject Node, int Depth)>(); pending.Push((root, 0));
        while (pending.TryPop(out var item))
        {
            if (!seen.Add(item.Node)) continue;
            if (seen.Count > 20000 || item.Depth > 128) throw new IOException("Owned visual/logical tree budget exceeded.");
            yield return item.Node;
            if (item.Node is Visual or System.Windows.Media.Media3D.Visual3D)
                for (int i = VisualTreeHelper.GetChildrenCount(item.Node) - 1; i >= 0; i--) pending.Push((VisualTreeHelper.GetChild(item.Node, i), item.Depth + 1));
            foreach (object child in LogicalTreeHelper.GetChildren(item.Node)) if (child is DependencyObject dependency) pending.Push((dependency, item.Depth + 1));
        }
    }
    public static bool Visible(DependencyObject node, FrameworkElement root)
    {
        for (DependencyObject? current = node; current != null;)
        {
            if (current is UIElement element && element.Visibility != Visibility.Visible) return false;
            if (ReferenceEquals(current, root)) return true;
            current = current is Visual or System.Windows.Media.Media3D.Visual3D ? VisualTreeHelper.GetParent(current) ?? LogicalTreeHelper.GetParent(current) : LogicalTreeHelper.GetParent(current);
        }
        return false;
    }
    public static async Task<object> Capture(FrameworkElement root, Window window, double width, double height, string output, string name, CancellationToken token, StartupSuppression suppressed)
    {
        if (!double.IsFinite(width) || !double.IsFinite(height) || width < window.MinWidth || height < window.MinHeight || width > 4096 || height > 2160 || width * height > 8_847_360) throw new IOException("Unsupported controlled DIP size.");
        suppressed.RequireWindow(window);
        root.ApplyTemplate(); root.Measure(new Size(width, height)); root.Arrange(new Rect(0, 0, width, height)); root.UpdateLayout();
        await Dispatcher.Yield(DispatcherPriority.Render); suppressed.RequireWindow(window); token.ThrowIfCancellationRequested(); root.UpdateLayout(); suppressed.RequireWindow(window);
        var nodes = Nodes(root).ToArray(); var rows = new List<object>(); var issues = new List<object>(); var ids = new HashSet<string>(StringComparer.Ordinal); var idNodeIndices = new Dictionary<string, List<int>>(StringComparer.Ordinal); long textBytes = 0; int visibleText = 0, positiveControls = 0;
        for (int nodeIndex = 0; nodeIndex < nodes.Length; nodeIndex++)
        {
            var node = nodes[nodeIndex];
            token.ThrowIfCancellationRequested();
            string id = AutomationProperties.GetAutomationId(node);
            if (id.Length > 0)
            {
                ids.Add(id);
                if (!idNodeIndices.TryGetValue(id, out var indices)) idNodeIndices.Add(id, indices = []);
                indices.Add(nodeIndex);
            }
            if (node is not FrameworkElement element)
            {
                rows.Add(new { nodeIndex, type = node.GetType().FullName, id, frameworkElement = false });
                continue;
            }
            bool visible = Visible(node, root); string text = Text(node); textBytes += System.Text.Encoding.UTF8.GetByteCount(text); if (textBytes > 1024 * 1024) throw new IOException("Captured text budget exceeded.");
            if (text.Length > 4096) text = text[..4096] + " [truncated]";
            Rect? bounds = null; string? transformError = null;
            try { bounds = ReferenceEquals(element, root) ? new Rect(0, 0, root.ActualWidth, root.ActualHeight) : element.TransformToAncestor(root).TransformBounds(new Rect(element.RenderSize)); }
            catch (InvalidOperationException error) { transformError = error.Message; issues.Add(new { kind = "UnexaminedLogicalOrPopupBounds", id, type = node.GetType().FullName, error = error.Message }); }
            double font = TextElement.GetFontSize(node); string foreground = BrushIdentity(TextElement.GetForeground(node));
            if (visible && text.Length > 0)
            {
                visibleText++;
                if (!double.IsFinite(font) || font < 16 - 0.01) issues.Add(new { kind = "Below16DipVisibleText", id, text, font });
                if (element.DesiredSize.Width > element.ActualWidth + 1 || element.DesiredSize.Height > element.ActualHeight + 1) issues.Add(new { kind = "DesiredExceedsAllocatedReview", id, text, desired = RectData(new Rect(element.DesiredSize)), actual = RectData(new Rect(element.RenderSize)) });
                if (bounds is { } b && (b.Left < -1 || b.Top < -1 || b.Right > width + 1 || b.Bottom > height + 1)) issues.Add(new { kind = "VisibleTextOutsideRootReview", id, text, bounds = RectData(b) });
            }
            if (visible && node is Control && element.ActualWidth > 1 && element.ActualHeight > 1) positiveControls++;
            object? scroll = node is ScrollViewer viewer ? new { horizontal = viewer.HorizontalScrollBarVisibility.ToString(), vertical = viewer.VerticalScrollBarVisibility.ToString(), computedHorizontal = viewer.ComputedHorizontalScrollBarVisibility.ToString(), computedVertical = viewer.ComputedVerticalScrollBarVisibility.ToString(), extentWidth = Number(viewer.ExtentWidth), extentHeight = Number(viewer.ExtentHeight), viewportWidth = Number(viewer.ViewportWidth), viewportHeight = Number(viewer.ViewportHeight) } : node is ScrollBar bar ? new { orientation = bar.Orientation.ToString(), value = Number(bar.Value), maximum = Number(bar.Maximum) } : null;
            if (visible && node is ScrollBar) issues.Add(new { kind = "VisibleScrollbarReview", id, type = node.GetType().Name });
            rows.Add(new { nodeIndex, type = node.GetType().FullName, id, name = AutomationProperties.GetName(node), elementName = element.Name, text, visibility = element.Visibility.ToString(), controlledAncestorVisible = visible, wpfIsVisible = element.IsVisible, element.IsEnabled,
                fontSizeDip = Number(font), fontFamily = TextElement.GetFontFamily(node).Source, foreground, background = Background(node), width = Number(element.ActualWidth), height = Number(element.ActualHeight), desired = RectData(new Rect(element.DesiredSize)), slot = RectData(LayoutInformation.GetLayoutSlot(element)), bounds = bounds.HasValue ? RectData(bounds.Value) : null,
                transformError, element.ClipToBounds, clip = element.Clip == null ? null : RectData(element.Clip.Bounds), renderTransform = element.RenderTransform.Value.ToString(CultureInfo.InvariantCulture), layoutTransform = element.LayoutTransform.Value.ToString(CultureInfo.InvariantCulture), scroll,
                textTrimming = node is TextBlock tb ? tb.TextTrimming.ToString() : null, textWrapping = node is TextBlock wrap ? wrap.TextWrapping.ToString() : node is TextBox box ? box.TextWrapping.ToString() : null });
        }
        // Template IDs may repeat; semantic action lookup remains exact-one in CaseDriver.
        var duplicateAutomationIds = idNodeIndices.Where(entry => entry.Value.Count > 1)
            .Select(entry => new { id = entry.Key, count = entry.Value.Count, nodeIndices = entry.Value.ToArray() }).ToArray();
        foreach (var duplicate in duplicateAutomationIds) issues.Add(new { kind = "DuplicateAutomationIdReview", duplicate.id, duplicate.count, duplicate.nodeIndices });
        var visibleCards = nodes.OfType<Button>().Where(button => AutomationProperties.GetAutomationId(button).StartsWith("Workflow", StringComparison.Ordinal) && Visible(button, root)).ToArray();
        if (visibleCards.Length != 0 && (visibleCards.Length != 3 || visibleCards.Any(button => button.ActualWidth < 1 || button.ActualHeight < 1))) throw new IOException("Expected three positively arranged actual Home cards.");
        var pages = nodes.OfType<FrameworkElement>().Where(element => element.Name == "Page").ToArray();
        if (pages.Length != 1) throw new IOException("Expected exactly one actual owned page layout boundary.");
        var pageBounds = pages[0].TransformToAncestor(root).TransformBounds(new Rect(pages[0].RenderSize));
        var pageIds = new HashSet<string>(StringComparer.Ordinal) { "WorkflowSetup", "WorkflowMakePortable", "WorkflowPackageAlreadyPortable", "SourceLocationColumn", "SourceChoicesColumn", "SourceFolder", "BrowseSourceFolder", "AlsoPortableInstaller", "PortableReadinessAlreadyPortable", "PortableReadinessConfigure", "SourceOutputSummary", "SavedTargetNote", "ProjectConfigOpen", "TemplateOpen", "AuditOpen", "UsePendingWorkflow", "SourceToolsPrevious", "SourceToolsNext" };
        var pageElements = new HashSet<FrameworkElement>(ReferenceEqualityComparer.Instance);
        foreach (var element in nodes.OfType<FrameworkElement>()) if (pageIds.Contains(AutomationProperties.GetAutomationId(element))) pageElements.Add(element);
        foreach (var card in visibleCards) foreach (var text in Nodes(card).OfType<TextBlock>()) pageElements.Add(text);
        foreach (var element in pageElements.Where(element => Visible(element, root)))
        {
            var bounds = element.TransformToAncestor(root).TransformBounds(new Rect(element.RenderSize));
            if (bounds.Left < pageBounds.Left - 1 || bounds.Top < pageBounds.Top - 1 || bounds.Right > pageBounds.Right + 1 || bounds.Bottom > pageBounds.Bottom + 1)
                issues.Add(new { kind = "SemanticControlOutsidePage", id = AutomationProperties.GetAutomationId(element), text = Text(element), bounds = RectData(bounds), pageBounds = RectData(pageBounds) });
        }
        if (root.ActualWidth < 1 || root.ActualHeight < 1 || positiveControls < 3 || visibleText < 3) throw new IOException("Empty/invisible controlled tree cannot establish visual/font evidence.");
        if (!ids.Contains("Home") || !ids.Contains("Appearance")) throw new IOException("Expected actual AppWrap root controls were not rendered.");
        var image = new RenderTargetBitmap((int)Math.Ceiling(width), (int)Math.Ceiling(height), 96, 96, PixelFormats.Pbgra32); image.Render(root);
        int stride = image.PixelWidth * 4; var pixels = new byte[stride * image.PixelHeight]; image.CopyPixels(pixels, stride, 0);
        long nonTransparent = 0, differing = 0; uint first = BitConverter.ToUInt32(pixels, 0);
        for (int i = 0; i < pixels.Length; i += 4) { if (pixels[i + 3] != 0) nonTransparent++; if (BitConverter.ToUInt32(pixels, i) != first) differing++; }
        if (nonTransparent < 100 || differing < 100) throw new IOException("Blank/uniform offscreen bitmap is incomplete evidence.");
        // Prove the original root above before adding the actual window-owned background: an opaque canvas cannot rescue a blank root.
        if (window.Background is not SolidColorBrush windowBrush || !double.IsFinite(windowBrush.Opacity) || windowBrush.Opacity is < 0 or > 1)
            throw new IOException("The actual resolved Window.Background is missing or outside the supported finite solid-brush contract.");
        var capturedWindowBackground = new { type = windowBrush.GetType().FullName, color = windowBrush.Color.ToString(), opacity = windowBrush.Opacity, colorAlpha = windowBrush.Color.A };
        bool opaqueCanvasApplied = windowBrush.Opacity == 1 && windowBrush.Color.A == 255;
        var canvas = new DrawingVisual();
        using (var drawing = canvas.RenderOpen())
        {
            drawing.DrawRectangle(windowBrush, null, new Rect(0, 0, width, height));
            // RenderTargetBitmap is96DPI; using its pixel dimensions as DIP preserves a1:1 original-root image without layout mutation.
            drawing.DrawImage(image, new Rect(0, 0, image.PixelWidth, image.PixelHeight));
        }
        var composed = new RenderTargetBitmap(image.PixelWidth, image.PixelHeight, 96, 96, PixelFormats.Pbgra32); composed.Render(canvas);
        long originalRootPixelCoverage = nonTransparent;
        string originalRootPixelSha256 = Trust.Hash(pixels);
        image = composed;
        string png = Path.Combine(output, name + ".png"); Trust.PathCheck(png);
        using var pngParent = Trust.Open(Path.GetDirectoryName(png)!, true);
        using (var stream = new FileStream(png, FileMode.CreateNew, FileAccess.Write, FileShare.Read)) { var encoder = new PngBitmapEncoder(); encoder.Frames.Add(BitmapFrame.Create(image)); encoder.Save(stream); stream.Flush(true); if (stream.Length > 64 * 1024 * 1024) throw new IOException("PNG byte budget exceeded."); }
        var report = new { png, pngSha256 = Trust.Hash(Trust.ReadBytes(png, 64 * 1024 * 1024)), widthDip = width, heightDip = height, dpi = 96, nodeCount = nodes.Length, visibleText, positiveControls, nonTransparentPixels = nonTransparent, differingPixels = differing, inheritedBodyFontDip = window.FontSize, rows, issues, duplicateAutomationIds,
            capturedWindowBackground, opaqueCanvasApplied, originalRootPixelCoverage, originalRootPixelSha256, compositionMode = "OriginalRoot96DpiBitmapThenActualWindowBrushCanvas1To1", captureActualWindowStyle = true, pageBounds = RectData(pageBounds), pageLayoutContract = "ExplicitHomeAndSourceSemanticBoundsIncludingHomeCardText",
            bodyDefault18Dip = window.FontSize >= 18, templateClippingNeedsHumanReview = true, controlledDetachedRoot = true, actualMonitorDpi = "NotExercised", accessibility = "NotCertified", logicalAndVisualEnumeration = "CompleteWithinBudgets; bounds errors listed individually" };
        Json.Write(Path.Combine(output, name + ".tree.json"), report);
        if (issues.Any(issue => System.Text.Json.JsonSerializer.SerializeToElement(issue, Json.Options).GetProperty("kind").GetString() is "Below16DipVisibleText" or "SemanticControlOutsidePage") || window.FontSize < 18) throw new IOException("Visible resolved text/body or owned Home/source page bounds violate the declared contract; capture retained.");
        return new { png, report = Path.Combine(output, name + ".tree.json"), width, height, nonTransparent, differing, issues = issues.Count };
    }
    static object RectData(Rect rect) => new { x = Number(rect.X), y = Number(rect.Y), width = Number(rect.Width), height = Number(rect.Height), empty = rect.IsEmpty };
    static double? Number(double value) => double.IsFinite(value) ? value : null;
    static string Text(DependencyObject node) => node switch { TextBlock block => block.Text, TextBox box => box.Text, ContentControl content when content.Content is string value => value, HeaderedContentControl header when header.Header is string value => value, _ => "" };
    static string BrushIdentity(Brush? brush) => brush is SolidColorBrush solid ? solid.Color.ToString() : brush?.GetType().FullName ?? "None";
    static string Background(DependencyObject node) => node switch { Control control => BrushIdentity(control.Background), Panel panel => BrushIdentity(panel.Background), Border border => BrushIdentity(border.Background), _ => "None" };
}
