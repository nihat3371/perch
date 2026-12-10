using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;

static class FakeAgy
{
    const int STD_INPUT_HANDLE = -10;
    const int STD_OUTPUT_HANDLE = -11;
    const uint ENABLE_PROCESSED_INPUT = 0x0001;
    const uint ENABLE_LINE_INPUT = 0x0002;
    const uint ENABLE_ECHO_INPUT = 0x0004;
    const uint ENABLE_VIRTUAL_TERMINAL_INPUT = 0x0200;
    const uint ENABLE_VIRTUAL_TERMINAL_PROCESSING = 0x0004;

    [StructLayout(LayoutKind.Sequential)]
    struct COORD { public short X, Y; }
    [StructLayout(LayoutKind.Sequential)]
    struct SMALL_RECT { public short Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)]
    struct CONSOLE_SCREEN_BUFFER_INFO
    {
        public COORD dwSize;
        public COORD dwCursorPosition;
        public short wAttributes;
        public SMALL_RECT srWindow;
        public COORD dwMaximumWindowSize;
    }

    [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr GetStdHandle(int nStdHandle);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool GetConsoleMode(IntPtr h, out uint mode);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetConsoleMode(IntPtr h, uint mode);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool GetConsoleScreenBufferInfo(IntPtr h, out CONSOLE_SCREEN_BUFFER_INFO info);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool GetNumberOfConsoleInputEvents(IntPtr h, out uint n);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool ReadFile(IntPtr h, byte[] buf, uint toRead, out uint read, IntPtr overlapped);

    static readonly UTF8Encoding Utf8NoBom = new UTF8Encoding(false);

    static Dictionary<string, string> ReadSimpleJson(string path)
    {
        var map = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        if (!File.Exists(path)) return map;
        string text = File.ReadAllText(path, Encoding.UTF8).TrimStart('\uFEFF');
        var matches = Regex.Matches(text, "\"((?:[^\"\\\\]|\\\\.)*)\"\\s*:\\s*\"((?:[^\"\\\\]|\\\\.)*)\"");
        foreach (Match m in matches)
            map[Unescape(m.Groups[1].Value)] = Unescape(m.Groups[2].Value);
        return map;
    }

    static string Unescape(string s)
    {
        var sb = new StringBuilder(s.Length);
        for (int i = 0; i < s.Length; i++)
        {
            if (s[i] == '\\' && i + 1 < s.Length)
            {
                char c = s[++i];
                switch (c)
                {
                    case 'n': sb.Append('\n'); break;
                    case 'r': sb.Append('\r'); break;
                    case 't': sb.Append('\t'); break;
                    case '\\': sb.Append('\\'); break;
                    case '"': sb.Append('"'); break;
                    case '/': sb.Append('/'); break;
                    default: sb.Append(c); break;
                }
            }
            else sb.Append(s[i]);
        }
        return sb.ToString();
    }

    static string Get(Dictionary<string, string> cfg, string key, string def)
    {
        string v;
        return cfg.TryGetValue(key, out v) ? v : def;
    }

    static void WriteOut(string s)
    {
        byte[] data = Utf8NoBom.GetBytes(s);
        using (var o = Console.OpenStandardOutput())
        {
            o.Write(data, 0, data.Length);
            o.Flush();
        }
    }

    static void RecordSeen(string dir, IntPtr hOut)
    {
        int cols = 0, rows = 0, winCols = 0, winRows = 0;
        CONSOLE_SCREEN_BUFFER_INFO info;
        if (GetConsoleScreenBufferInfo(hOut, out info))
        {
            cols = info.dwSize.X;
            rows = info.dwSize.Y;
            winCols = info.srWindow.Right - info.srWindow.Left + 1;
            winRows = info.srWindow.Bottom - info.srWindow.Top + 1;
        }
        var lines = new[]
        {
            "CWD=" + Environment.CurrentDirectory,
            "COLS=" + cols,
            "ROWS=" + rows,
            "WIN_COLS=" + winCols,
            "WIN_ROWS=" + winRows
        };
        File.WriteAllText(Path.Combine(dir, "seen.txt"), string.Join("\n", lines) + "\n", Utf8NoBom);
    }

    static int ReadRawByte(IntPtr hIn)
    {
        byte[] b = new byte[1];
        uint n;
        if (!ReadFile(hIn, b, 1, out n, IntPtr.Zero) || n == 0) return -1;
        return b[0];
    }

    static void Main()
    {
        string dir = AppDomain.CurrentDomain.BaseDirectory;
        var cfg = ReadSimpleJson(Path.Combine(dir, "fake.json"));
        string mode = Get(cfg, "mode", "normal");
        string screenFile = Get(cfg, "screen_file", "");

        IntPtr hIn = GetStdHandle(STD_INPUT_HANDLE);
        IntPtr hOut = GetStdHandle(STD_OUTPUT_HANDLE);

        uint outMode;
        if (GetConsoleMode(hOut, out outMode))
            SetConsoleMode(hOut, outMode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);

        uint inMode;
        if (GetConsoleMode(hIn, out inMode))
        {
            uint raw = (inMode & ~(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT)) | ENABLE_VIRTUAL_TERMINAL_INPUT;
            SetConsoleMode(hIn, raw);
        }

        RecordSeen(dir, hOut);

        if (mode == "login")
        {
            // The real signed-out screen: Enter here would start a browser sign-in
            WriteOut("Welcome to the Antigravity CLI. You are currently not signed in.\r\nSelect login method:\r\n> 1. Google OAuth\r\n  2. Use a Google Cloud project\r\n");
            var keys = new StringBuilder();
            while (true)
            {
                int k = ReadRawByte(hIn);
                if (k < 0) return;
                keys.Append((char)k);
                File.WriteAllText(Path.Combine(dir, "keys.txt"), keys.ToString(), Utf8NoBom);
            }
        }

        if (mode == "flash_login")
        {
            // The real start: the login menu shows for a moment, then the saved token loads.
            // Any key that arrives before the prompt is recorded.
            WriteOut("You are currently not signed in.\r\nSelect login method:\r\n> 1. Google OAuth\r\n");
            Thread.Sleep(1500);
            uint pending;
            if (GetNumberOfConsoleInputEvents(hIn, out pending) && pending > 0)
                File.WriteAllText(Path.Combine(dir, "keys.txt"), "early:" + pending, Utf8NoBom);
        }

        WriteOut("\x1b[36mAntigravity (Fake)\x1b[0m\r\n> \r\n\x1b[90m? for shortcuts\x1b[0m\r\n");

        var seenIn = new StringBuilder();
        while (true)
        {
            int b = ReadRawByte(hIn);
            if (b < 0) return;
            char ch = (char)b;
            seenIn.Append(ch);
            if (ch == '\r' || ch == '\n')
            {
                if (seenIn.ToString().IndexOf("/usage", StringComparison.Ordinal) >= 0) break;
            }
        }

        if (mode == "timeout")
        {
            WriteOut("\r\nFetching usage...\r\n");
            Thread.Sleep(Timeout.Infinite);
            return;
        }

        string screen = "";
        if (!string.IsNullOrEmpty(screenFile) && File.Exists(screenFile))
            screen = File.ReadAllText(screenFile, Encoding.UTF8).TrimStart('\uFEFF');
        else
            screen = Get(cfg, "screen_text", "");

        string norm = screen.Replace("\r\n", "\n").Replace("\r", "\n").Replace("\n", "\r\n");
        WriteOut("\r\n\x1b[1m" + norm + "\x1b[0m\r\n");

        Thread.Sleep(Timeout.Infinite);
    }
}
