using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Media;

namespace DiskBento;

public class FolderNode
{
    public string Name { get; set; } = "";
    public string FullPath { get; set; } = "";
    public long Size { get; set; }
    public long FileCount { get; set; }
    public bool IsFilesBucket { get; set; }
    public FolderNode? Parent { get; set; }
    public List<FolderNode> Children { get; } = new();
}

public class ScanContext
{
    public long Files;
    public long Bytes;
    public volatile string CurrentPath = "";
}

public enum TileKind { Disk, Folder, Files, Other }

public class BentoItem
{
    public string Title { get; set; } = "";
    public string SizeText { get; set; } = "";
    public string Subtitle { get; set; } = "";
    public string Tooltip { get; set; } = "";
    public long Value { get; set; }
    public double? Usage { get; set; }
    public TileKind Kind { get; set; }
    public FolderNode? Node { get; set; }
    public string? DriveRoot { get; set; }
    public string? Path { get; set; }
    public Color C1 { get; set; }
    public Color C2 { get; set; }
    public bool Clickable { get; set; }
}

public static class Fmt
{
    private static readonly string[] Units = { "B", "KB", "MB", "GB", "TB", "PB" };

    public static string Size(long bytes)
    {
        double v = bytes;
        int i = 0;
        while (v >= 1024 && i < Units.Length - 1) { v /= 1024; i++; }
        return i == 0 ? $"{bytes} B" : $"{v:0.#} {Units[i]}";
    }
}
