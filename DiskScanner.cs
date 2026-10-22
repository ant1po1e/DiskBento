using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Security;
using System.Threading;
using System.Threading.Tasks;

namespace DiskBento;

public static class DiskScanner
{
    public static FolderNode? Scan(string rootPath, ScanContext ctx, CancellationToken ct)
    {
        var root = ScanDir(new DirectoryInfo(rootPath), null, rootPath, ctx, ct, 0);
        return ct.IsCancellationRequested ? null : root;
    }

    private static FolderNode ScanDir(DirectoryInfo dir, FolderNode? parent, string name,
                                      ScanContext ctx, CancellationToken ct, int depth)
    {
        var node = new FolderNode { Name = name, FullPath = dir.FullName, Parent = parent };
        if (ct.IsCancellationRequested) return node;

        ctx.CurrentPath = dir.FullName;

        long ownSize = 0, ownCount = 0;
        var subDirs = new List<DirectoryInfo>();

        try
        {
            foreach (var entry in dir.EnumerateFileSystemInfos())
            {
                if (ct.IsCancellationRequested) return node;
                if ((entry.Attributes & FileAttributes.ReparsePoint) != 0) continue;

                if (entry is DirectoryInfo d) subDirs.Add(d);
                else if (entry is FileInfo f)
                {
                    try { ownSize += f.Length; ownCount++; } catch { }
                }
            }
        }
        catch (Exception ex) when (ex is UnauthorizedAccessException or IOException or SecurityException)
        {
        }

        Interlocked.Add(ref ctx.Files, ownCount);
        Interlocked.Add(ref ctx.Bytes, ownSize);

        var kids = new FolderNode[subDirs.Count];
        if (depth < 2 && subDirs.Count > 1)
        {
            Parallel.For(0, subDirs.Count,
                new ParallelOptions { MaxDegreeOfParallelism = Environment.ProcessorCount },
                i => kids[i] = ScanDir(subDirs[i], node, subDirs[i].Name, ctx, ct, depth + 1));
        }
        else
        {
            for (int i = 0; i < subDirs.Count; i++)
                kids[i] = ScanDir(subDirs[i], node, subDirs[i].Name, ctx, ct, depth + 1);
        }

        node.Children.AddRange(kids);

        if (ownSize > 0 && kids.Length > 0)
        {
            node.Children.Add(new FolderNode
            {
                Name = "Files in this folder",
                FullPath = dir.FullName,
                Size = ownSize,
                FileCount = ownCount,
                IsFilesBucket = true,
                Parent = node
            });
        }

        node.Size = ownSize + kids.Sum(k => k.Size);
        node.FileCount = ownCount + kids.Sum(k => k.FileCount);
        return node;
    }
}
