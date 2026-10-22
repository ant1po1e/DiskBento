using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;

namespace DiskBento;

public static class Treemap
{
    public static Rect[] Layout(IReadOnlyList<double> values, Rect bounds)
    {
        int n = values.Count;
        var result = new Rect[n];
        if (n == 0) return result;

        double total = values.Sum();
        double scale = bounds.Width * bounds.Height / total;
        var areas = values.Select(v => v * scale).ToArray();

        var rem = bounds;
        int i = 0;
        while (i < n)
        {
            double side = Math.Min(rem.Width, rem.Height);
            int j = i;
            double sum = 0, worst = double.MaxValue;

            while (j < n)
            {
                double s = sum + areas[j];
                double w = Worst(s, areas[i], areas[j], side);
                if (j > i && w > worst) break;
                sum = s; worst = w; j++;
            }

            if (rem.Width >= rem.Height)
            {
                double colW = sum / rem.Height, y = rem.Top;
                for (int k = i; k < j; k++)
                {
                    double h = areas[k] / colW;
                    result[k] = new Rect(rem.Left, y, colW, h);
                    y += h;
                }
                rem = new Rect(rem.Left + colW, rem.Top, Math.Max(0, rem.Width - colW), rem.Height);
            }
            else
            {
                double rowH = sum / rem.Width, x = rem.Left;
                for (int k = i; k < j; k++)
                {
                    double w = areas[k] / rowH;
                    result[k] = new Rect(x, rem.Top, w, rowH);
                    x += w;
                }
                rem = new Rect(rem.Left, rem.Top + rowH, rem.Width, Math.Max(0, rem.Height - rowH));
            }
            i = j;
        }
        return result;
    }

    private static double Worst(double sum, double max, double min, double side)
    {
        double s2 = side * side;
        return Math.Max(s2 * max / (sum * sum), sum * sum / (s2 * min));
    }
}
