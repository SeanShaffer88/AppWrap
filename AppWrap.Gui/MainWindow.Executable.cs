using System.Windows;
using System.Windows.Controls;

namespace AppWrap.Gui;
public partial class MainWindow
{
    private string executableFilter = "";
    private int executablePage;
    private void RenderExecutableChoices(StackPanel panel)
    {
        var search = new TextBox { Text = executableFilter, FontSize = 18, ToolTip = "Filter launch files by name or relative path" }; panel.Children.Add(search);
        var results = new StackPanel(); panel.Children.Add(results);
        void Draw()
        {
            results.Children.Clear(); var choices = executables.Where(p => p.Contains(executableFilter, StringComparison.OrdinalIgnoreCase)).ToArray(); var count = UiRowsPerPage + 2;
            foreach (var path in choices.Skip(executablePage * count).Take(count))
            {
                var captured = path; var pick = SmallButton((captured == executable ? "Selected · " : "") + captured, "ChooseExecutable");
                pick.ToolTip = captured; pick.HorizontalContentAlignment = HorizontalAlignment.Left; pick.Click += (_, _) => { executable = captured; Draw(); }; results.Children.Add(pick);
            }
            var bar = new WrapPanel(); var previous = SmallButton("Previous Files", "ExePrevious"); previous.Click += (_, _) => { executablePage = Math.Max(0, executablePage - 1); Draw(); }; var next = SmallButton("Next Files", "ExeNext"); next.Click += (_, _) => { executablePage = Math.Min(Math.Max(0, (choices.Length - 1) / count), executablePage + 1); Draw(); }; bar.Children.Add(previous); bar.Children.Add(next); results.Children.Add(bar);
            results.Children.Add(Label(string.IsNullOrWhiteSpace(executable) ? "Select The Application People Normally Open" : "Selected: " + executable));
        }
        search.TextChanged += (_, _) => { executableFilter = search.Text; executablePage = 0; Draw(); }; Draw();
    }
}
