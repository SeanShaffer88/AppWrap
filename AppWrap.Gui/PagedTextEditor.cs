using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Input;

namespace AppWrap.Gui;

/// <summary>A bounded viewport over an exact canonical text draft. Paging never saves/discards text.</summary>
internal sealed class PagedTextEditor : ContentControl
{
    private const int PageCharacters = 480;
    private readonly Func<string> read;
    private readonly Action<string>? write;
    private int offset, visibleCount;
    private bool rendering;
    private readonly TextBox editor = new() { AcceptsReturn = true, AcceptsTab = true, TextWrapping = TextWrapping.Wrap,
        FontFamily = new FontFamily("Consolas, Cascadia Mono"), FontSize = 16, Height = SystemParameters.WorkArea.Height < 850 ? 180 : 220,
        HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, VerticalScrollBarVisibility = ScrollBarVisibility.Disabled,
        VerticalContentAlignment = VerticalAlignment.Top };
    private readonly TextBlock position = new() { FontSize = 16, VerticalAlignment = VerticalAlignment.Center };
    private readonly TextBox find = new() { Width = 120, FontSize = 16, MinHeight = 36, ToolTip = "Find text or enter a line number" };
    internal PagedTextEditor(Func<string> read, Action<string>? write = null, int startLine = 1)
    {
        this.read = read; this.write = write; editor.IsReadOnly = write == null;
        var root = new StackPanel(); var bar = new WrapPanel { Margin = new(0, 4, 0, 4) };
        Button Add(string label, Action action)
        { var b = new Button { Content = label, FontSize = 16, MinHeight = 36, Padding = new(8, 3, 8, 3), Margin = new(0, 0, 4, 0) }; b.Click += (_, _) => action(); bar.Children.Add(b); return b; }
        Add("Previous", () => { offset = Math.Max(0, offset - PageCharacters); Refresh(); });
        Add("Next", () => { offset = Math.Min(read().Length, offset + visibleCount); Refresh(); });
        bar.Children.Add(find); Add("Find", () => { var at = read().IndexOf(find.Text, Math.Min(read().Length, offset + 1), StringComparison.OrdinalIgnoreCase); if (at < 0) at = read().IndexOf(find.Text, StringComparison.OrdinalIgnoreCase); if (at >= 0) { offset = at; Refresh(); editor.Select(0, Math.Min(find.Text.Length, visibleCount)); } });
        Add("Go To Line", () => { if (int.TryParse(find.Text, out var line)) GoToLine(line); });
        root.Children.Add(bar); root.Children.Add(position); root.Children.Add(editor); Content = root;
        editor.TextChanged += (_, _) =>
        {
            if (rendering || this.write == null) return;
            var entire = read(); var text = entire[..offset] + editor.Text + entire[(offset + visibleCount)..];
            visibleCount = editor.Text.Length; this.write(text); UpdatePosition();
            if (visibleCount > PageCharacters) Dispatcher.BeginInvoke(new Action(Refresh));
        };
        editor.PreviewKeyDown += (_, e) => { if (e.Key == Key.Tab && Keyboard.Modifiers.HasFlag(ModifierKeys.Control)) { e.Handled = true; editor.MoveFocus(new TraversalRequest(Keyboard.Modifiers.HasFlag(ModifierKeys.Shift) ? FocusNavigationDirection.Previous : FocusNavigationDirection.Next)); } };
        GoToLine(startLine);
    }
    internal void GoToLine(int line)
    {
        var text = read(); offset = 0;
        for (var current = 1; current < Math.Max(1, line); current++) { var next = text.IndexOf('\n', offset); if (next < 0) break; offset = next + 1; }
        Refresh();
    }
    private void UpdatePosition()
    {
        var text = read(); var line = text.AsSpan(0, Math.Min(offset, text.Length)).Count('\n') + 1;
        position.Text = $"Line {line} · Characters {offset + 1}–{offset + visibleCount} / {text.Length} · {(write == null ? "Read Only" : "Draft Updated In Project")}";
    }
    private void Refresh()
    {
        rendering = true; var text = read(); offset = Math.Clamp(offset, 0, text.Length);
        visibleCount = Math.Min(PageCharacters, text.Length - offset);
        var lines = 0;
        for (var index = 0; index < visibleCount; index++)
            if (text[offset + index] == '\n' && ++lines >= 7) { visibleCount = index + 1; break; }
        if (visibleCount > 0 && offset + visibleCount < text.Length && char.IsHighSurrogate(text[offset + visibleCount - 1])) visibleCount--;
        editor.Text = text.Substring(offset, visibleCount); rendering = false; UpdatePosition();
    }
}
