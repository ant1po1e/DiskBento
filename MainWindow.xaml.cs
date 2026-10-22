using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;

namespace DiskBento;

public partial class MainWindow : Window
{
    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int value, int size);

    private static readonly (string, string)[] Palette =
    {
        ("#5B6CFF", "#8F5BFF"), ("#00B8A9", "#0F7BFF"), ("#FF7A59", "#FF4D8D"),
        ("#F2B33D", "#FF7F3D"), ("#2BCB9B", "#0E9AA7"), ("#A855F7", "#EC4899"),
        ("#38BDF8", "#6366F1"), ("#F43F5E", "#FB923C"), ("#7BC62D", "#12B886"),
        ("#14B8A6", "#3B82F6"), ("#E879F9", "#7C3AED"), ("#FBBF24", "#EF4444"),
    };

    private const int MaxTiles = 12;
    private const double MinFraction = 0.02;
    private const double MinTileW = 120;
    private const double MinTileH = 80;

    private readonly Dictionary<string, FolderNode> _cache = new(StringComparer.OrdinalIgnoreCase);
    private readonly DispatcherTimer _timer = new() { Interval = TimeSpan.FromMilliseconds(120) };
    private List<DriveInfo> _drives = new();
    private FolderNode? _current;
    private CancellationTokenSource? _cts;
    private ScanContext? _ctx;

    public MainWindow()
    {
        InitializeComponent();
        _timer.Tick += (_, _) =>
        {
            if (_ctx == null) return;
            ScanPath.Text = _ctx.CurrentPath;
            ScanStats.Text = $"{Interlocked.Read(ref _ctx.Files):N0} files  ·  {Fmt.Size(Interlocked.Read(ref _ctx.Bytes))}";
        };
    }

    private void Window_Loaded(object sender, RoutedEventArgs e)
    {
        try
        {
            int on = 1;
            DwmSetWindowAttribute(new WindowInteropHelper(this).Handle, 20, ref on, sizeof(int));
        }
        catch { }

        LoadDrives();
        UpdateChrome();
        Render(true);
    }

    private void BentoHost_SizeChanged(object sender, SizeChangedEventArgs e) => Render(false);

    private void LoadDrives()
    {
        _drives = DriveInfo.GetDrives()
            .Where(d => d.DriveType != DriveType.CDRom && SafeReady(d) && d.TotalSize > 0)
            .ToList();
    }

    private static bool SafeReady(DriveInfo d) { try { return d.IsReady; } catch { return false; } }

    private static string DriveTitle(DriveInfo d)
    {
        string label;
        try { label = string.IsNullOrWhiteSpace(d.VolumeLabel) ? "Local Disk" : d.VolumeLabel; }
        catch { label = "Disk"; }
        return $"{label} ({d.Name.TrimEnd('\\')})";
    }

    private async Task ScanAsync(string rootPath)
    {
        _cts = new CancellationTokenSource();
        _ctx = new ScanContext();
        var ctx = _ctx;
        var token = _cts.Token;

        ScanTitle.Text = $"Scanning {rootPath}";
        ScanPath.Text = "";
        ScanStats.Text = "0 files";
        ScanOverlay.Visibility = Visibility.Visible;
        BtnRescan.IsEnabled = BtnUp.IsEnabled = false;
        _timer.Start();

        try
        {
            var root = await Task.Run(() => DiskScanner.Scan(rootPath, ctx, token));
            if (root != null)
            {
                _cache[rootPath] = root;
                _current = root;
            }
        }
        finally
        {
            _timer.Stop();
            ScanOverlay.Visibility = Visibility.Collapsed;
            _ctx = null;
        }

        UpdateChrome();
        Render(true);
    }

    private void BtnCancel_Click(object sender, RoutedEventArgs e) => _cts?.Cancel();

    private void BtnUp_Click(object sender, RoutedEventArgs e) => NavigateTo(_current?.Parent);

    private async void BtnRescan_Click(object sender, RoutedEventArgs e)
    {
        if (_current == null)
        {
            LoadDrives();
            UpdateChrome();
            Render(true);
            return;
        }
        var root = _current;
        while (root.Parent != null) root = root.Parent;
        await ScanAsync(root.FullPath);
    }

    private void NavigateTo(FolderNode? node)
    {
        _current = node;
        UpdateChrome();
        Render(true);
    }

    private void UpdateChrome()
    {
        Crumbs.Children.Clear();
        AddCrumb("All disks", () => NavigateTo(null), _current == null);

        var chain = new List<FolderNode>();
        for (var n = _current; n != null; n = n.Parent) chain.Insert(0, n);
        foreach (var node in chain)
        {
            Crumbs.Children.Add(new TextBlock
            {
                Text = "›", Foreground = (Brush)FindResource("Muted"),
                VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(2, 0, 2, 0)
            });
            var captured = node;
            AddCrumb(node.Name.TrimEnd('\\') is { Length: > 0 } s ? s : node.Name,
                     () => NavigateTo(captured), node == _current);
        }

        BtnUp.IsEnabled = _current != null;
        BtnRescan.IsEnabled = true;
        BtnRescan.Content = _current == null ? "Reload disks" : "Rescan";

        if (_current == null)
        {
            long total = _drives.Sum(d => d.TotalSize);
            long free = _drives.Sum(d => d.TotalFreeSpace);
            SummaryText.Text = $"{_drives.Count} disks  ·  {Fmt.Size(total - free)} used of {Fmt.Size(total)}";
            HintText.Text = "Click a disk to scan its contents. Tile area follows disk capacity.";
        }
        else
        {
            SummaryText.Text = $"{Fmt.Size(_current.Size)}  ·  {_current.FileCount:N0} files";
            HintText.Text = "Click a folder to drill down. Right-click to open it in Explorer. Tile area follows folder size.";
        }
    }

    private void AddCrumb(string text, Action onClick, bool isLast)
    {
        var btn = new Button
        {
            Content = text,
            Style = (Style)FindResource("CrumbButton"),
            IsHitTestVisible = !isLast
        };
        if (isLast)
        {
            btn.Foreground = (Brush)FindResource("Text");
            btn.FontWeight = FontWeights.SemiBold;
        }
        btn.Click += (_, _) => onClick();
        Crumbs.Children.Add(btn);
    }

    private void Render(bool animate)
    {
        BentoCanvas.Children.Clear();
        double w = BentoHost.ActualWidth, h = BentoHost.ActualHeight;
        if (w < 80 || h < 80) return;

        List<BentoItem> items;
        Rect[] rects;
        if (_current == null)
        {
            items = BuildDriveItems().OrderByDescending(i => i.Value).ToList();
            rects = Treemap.Layout(items.Select(i => (double)Math.Max(i.Value, 1)).ToList(), new Rect(0, 0, w, h));
        }
        else
        {
            (items, rects) = BuildFolderLayout(_current, w, h);
        }

        if (items.Count == 0)
        {
            ShowEmpty(w, h, _current == null ? "No readable disks found." : "This folder is empty.");
            return;
        }

        for (int i = 0; i < items.Count; i++) AddTile(items[i], rects[i], i, animate);
    }

    private void ShowEmpty(double w, double h, string text)
    {
        var tb = new TextBlock
        {
            Text = text, FontSize = 16, Foreground = (Brush)FindResource("Muted"),
            Width = w, TextAlignment = TextAlignment.Center
        };
        Canvas.SetTop(tb, h / 2 - 12);
        BentoCanvas.Children.Add(tb);
    }

    private List<BentoItem> BuildDriveItems()
    {
        var list = new List<BentoItem>();
        for (int i = 0; i < _drives.Count; i++)
        {
            var d = _drives[i];
            long used = d.TotalSize - d.TotalFreeSpace;
            double pct = (double)used / d.TotalSize;
            var (c1, c2) = Colors(i);
            list.Add(new BentoItem
            {
                Title = DriveTitle(d),
                SizeText = Fmt.Size(used),
                Subtitle = $"{pct:P0} used  ·  {Fmt.Size(d.TotalFreeSpace)} free of {Fmt.Size(d.TotalSize)}",
                Tooltip = $"{DriveTitle(d)}\nCapacity {Fmt.Size(d.TotalSize)}\nUsed {Fmt.Size(used)}\nFree {Fmt.Size(d.TotalFreeSpace)}",
                Value = d.TotalSize,
                Usage = pct,
                Kind = TileKind.Disk,
                DriveRoot = d.Name,
                Path = d.Name,
                C1 = c1, C2 = c2,
                Clickable = true
            });
        }
        return list;
    }

    private (List<BentoItem>, Rect[]) BuildFolderLayout(FolderNode node, double w, double h)
    {
        var kids = node.Children.Where(c => c.Size > 0).OrderByDescending(c => c.Size).ToList();
        if (kids.Count == 0 || node.Size <= 0) return (new List<BentoItem>(), Array.Empty<Rect>());

        var main = new List<FolderNode>();
        var rest = new List<FolderNode>();
        foreach (var k in kids)
        {
            if (main.Count < MaxTiles && (double)k.Size / node.Size >= MinFraction) main.Add(k);
            else rest.Add(k);
        }
        if (rest.Count == 1) { main.Add(rest[0]); rest.Clear(); }

        while (true)
        {
            var items = new List<BentoItem>();
            for (int i = 0; i < main.Count; i++) items.Add(FolderItem(main[i], i, node));
            if (rest.Count > 0) items.Add(OtherItem(rest, node));
            items = items.OrderByDescending(i => i.Value).ToList();

            var rects = Treemap.Layout(items.Select(i => (double)Math.Max(i.Value, 1)).ToList(),
                                       new Rect(0, 0, w, h));

            bool tooSmall = rects.Any(r => r.Width < MinTileW || r.Height < MinTileH);
            if (!tooSmall || main.Count <= 1) return (items, rects);

            rest.Add(main[^1]);
            main.RemoveAt(main.Count - 1);
        }
    }

    private static BentoItem FolderItem(FolderNode k, int rank, FolderNode parent)
    {
        double pct = (double)k.Size / parent.Size * 100;
        var (c1, c2) = k.IsFilesBucket
            ? (Color.FromRgb(0x4D, 0x55, 0x6B), Color.FromRgb(0x36, 0x3C, 0x4E))
            : Colors(rank);
        return new BentoItem
        {
            Title = k.Name,
            SizeText = Fmt.Size(k.Size),
            Subtitle = $"{pct:0.#}%  ·  {k.FileCount:N0} files",
            Tooltip = $"{k.FullPath}\n{Fmt.Size(k.Size)}  ({pct:0.#}%)",
            Value = k.Size,
            Kind = k.IsFilesBucket ? TileKind.Files : TileKind.Folder,
            Node = k,
            Path = k.FullPath,
            C1 = c1, C2 = c2,
            Clickable = !k.IsFilesBucket && k.Children.Count > 0
        };
    }

    private static BentoItem OtherItem(List<FolderNode> rest, FolderNode parent)
    {
        long sum = rest.Sum(r => r.Size);
        double pct = (double)sum / parent.Size * 100;
        return new BentoItem
        {
            Title = $"Others ({rest.Count} items)",
            SizeText = Fmt.Size(sum),
            Subtitle = $"{pct:0.#}%",
            Tooltip = $"{rest.Count} small items\n{Fmt.Size(sum)}",
            Value = sum,
            Kind = TileKind.Other,
            C1 = Color.FromRgb(0x2E, 0x33, 0x44), C2 = Color.FromRgb(0x24, 0x28, 0x36),
            Clickable = false
        };
    }

    private static (Color, Color) Colors(int index)
    {
        var (a, b) = Palette[index % Palette.Length];
        return ((Color)ColorConverter.ConvertFromString(a), (Color)ColorConverter.ConvertFromString(b));
    }

    private void AddTile(BentoItem it, Rect r, int index, bool animate)
    {
        const double gap = 5;
        r.Inflate(-gap, -gap);
        if (r.Width < 6 || r.Height < 6) return;

        double m = Math.Min(r.Width, r.Height);
        var tile = new Border
        {
            Width = r.Width,
            Height = r.Height,
            CornerRadius = new CornerRadius(Math.Clamp(m / 6, 8, 22)),
            Background = new LinearGradientBrush(it.C1, it.C2, 45),
            BorderBrush = Brushes.Transparent,
            BorderThickness = new Thickness(2),
            Padding = new Thickness(Math.Clamp(m / 9, 6, 20)),
            ClipToBounds = true,
            ToolTip = it.Tooltip,
            Cursor = it.Clickable ? Cursors.Hand : Cursors.Arrow,
            RenderTransformOrigin = new Point(0.5, 0.5),
            RenderTransform = new ScaleTransform(1, 1)
        };

        var grid = new Grid();
        grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        grid.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });

        bool showTitle = r.Width > 64 && r.Height > 36;
        bool hasOpen = !string.IsNullOrEmpty(it.Path) && r.Width > 100 && r.Height > 60;
        bool showSize = r.Width > 70 && r.Height > 70;
        bool showSub = r.Width > 150 && r.Height > 105;

        if (showTitle)
        {
            grid.Children.Add(new TextBlock
            {
                Text = it.Title,
                Margin = new Thickness(0, 0, hasOpen ? 36 : 0, 0),
                FontSize = Math.Clamp(m / 9, 11, 20),
                FontWeight = FontWeights.SemiBold,
                Foreground = Brushes.White,
                TextTrimming = TextTrimming.CharacterEllipsis
            });
        }

        var bottom = new StackPanel { VerticalAlignment = VerticalAlignment.Bottom };
        if (showSize)
        {
            bottom.Children.Add(new TextBlock
            {
                Text = it.SizeText,
                FontSize = Math.Clamp(Math.Min(m / 4.5, r.Width / 6.5), 14, 40),
                FontWeight = FontWeights.Bold,
                Foreground = Brushes.White,
                TextTrimming = TextTrimming.CharacterEllipsis
            });
        }
        if (showSub)
        {
            bottom.Children.Add(new TextBlock
            {
                Text = it.Subtitle,
                FontSize = 12,
                Margin = new Thickness(0, 2, 0, 0),
                Foreground = new SolidColorBrush(Color.FromArgb(205, 255, 255, 255)),
                TextTrimming = TextTrimming.CharacterEllipsis
            });
        }
        if (it.Usage is double u && r.Height > 90)
        {
            u = Math.Clamp(u, 0.002, 0.998);
            var bar = new Grid { Height = 8, Margin = new Thickness(0, 10, 0, 0) };
            bar.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(u, GridUnitType.Star) });
            bar.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1 - u, GridUnitType.Star) });
            var track = new Border
            {
                Background = new SolidColorBrush(Color.FromArgb(70, 255, 255, 255)),
                CornerRadius = new CornerRadius(4)
            };
            Grid.SetColumnSpan(track, 2);
            bar.Children.Add(track);
            bar.Children.Add(new Border { Background = Brushes.White, CornerRadius = new CornerRadius(4) });
            bottom.Children.Add(bar);
        }
        Grid.SetRow(bottom, 2);
        grid.Children.Add(bottom);

        if (hasOpen)
        {
            var normal = new SolidColorBrush(Color.FromArgb(55, 255, 255, 255));
            var hover = new SolidColorBrush(Color.FromArgb(125, 255, 255, 255));
            var openBtn = new Border
            {
                Width = 28,
                Height = 28,
                CornerRadius = new CornerRadius(14),
                Background = normal,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Top,
                Cursor = Cursors.Hand,
                ToolTip = "Open in Explorer",
                Child = new TextBlock
                {
                    Text = "\uE838",
                    FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"),
                    FontSize = 14,
                    Foreground = Brushes.White,
                    HorizontalAlignment = HorizontalAlignment.Center,
                    VerticalAlignment = VerticalAlignment.Center
                }
            };
            openBtn.MouseEnter += (_, _) => openBtn.Background = hover;
            openBtn.MouseLeave += (_, _) => openBtn.Background = normal;
            openBtn.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                OpenInExplorer(it.Path!);
            };
            Grid.SetRowSpan(openBtn, 3);
            grid.Children.Add(openBtn);
        }
        tile.Child = grid;

        if (it.Clickable)
        {
            tile.MouseEnter += (_, _) => tile.BorderBrush = new SolidColorBrush(Color.FromArgb(170, 255, 255, 255));
            tile.MouseLeave += (_, _) => tile.BorderBrush = Brushes.Transparent;
            tile.MouseLeftButtonUp += async (_, _) => await OnTileClick(it);
        }
        if (!string.IsNullOrEmpty(it.Path))
        {
            var menu = new ContextMenu();
            var open = new MenuItem { Header = "Open in Explorer" };
            open.Click += (_, _) => OpenInExplorer(it.Path!);
            menu.Items.Add(open);
            tile.ContextMenu = menu;
        }

        Canvas.SetLeft(tile, r.Left);
        Canvas.SetTop(tile, r.Top);
        BentoCanvas.Children.Add(tile);

        if (animate)
        {
            var begin = TimeSpan.FromMilliseconds(index * 45);
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            var dur = TimeSpan.FromMilliseconds(380);
            tile.Opacity = 0;
            tile.BeginAnimation(OpacityProperty,
                new DoubleAnimation(0, 1, dur) { BeginTime = begin, EasingFunction = ease });
            var st = (ScaleTransform)tile.RenderTransform;
            var grow = new DoubleAnimation(0.9, 1, dur) { BeginTime = begin, EasingFunction = ease };
            st.BeginAnimation(ScaleTransform.ScaleXProperty, grow);
            st.BeginAnimation(ScaleTransform.ScaleYProperty, grow);
        }
    }

    private async Task OnTileClick(BentoItem it)
    {
        if (it.Kind == TileKind.Disk && it.DriveRoot != null)
        {
            if (_cache.TryGetValue(it.DriveRoot, out var cached)) NavigateTo(cached);
            else await ScanAsync(it.DriveRoot);
        }
        else if (it.Kind == TileKind.Folder && it.Node != null)
        {
            NavigateTo(it.Node);
        }
    }

    private static void OpenInExplorer(string path)
    {
        try { Process.Start(new ProcessStartInfo("explorer.exe", $"\"{path}\"") { UseShellExecute = true }); }
        catch { }
    }
}
