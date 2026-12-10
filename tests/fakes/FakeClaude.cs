using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;

static class FakeClaude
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
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool ReadFile(IntPtr h, byte[] buf, uint toRead, out uint read, IntPtr overlapped);

    static readonly UTF8Encoding Utf8NoBom = new UTF8Encoding(false);

    static Dictionary<string, string> ReadSimpleJson(string path)
    {
        var map = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        if (!File.Exists(path)) return map;
        string text = File.ReadAllText(path, Encoding.UTF8).TrimStart('\uFEFF');
        var matches = Regex.Matches(text, "\"((?:[^\"\\\\]|\\\\.)*)\"\\s*:\\s*\"((?:[^\"\\\\]|\\\\.)*)\"");
        foreach (Match m in matches)
        {
            string k = Unescape(m.Groups[1].Value);
            string v = Unescape(m.Groups[2].Value);
            map[k] = v;
        }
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
                    case 'u':
                        if (i + 4 < s.Length)
                        {
                            int code;
                            if (int.TryParse(s.Substring(i + 1, 4), System.Globalization.NumberStyles.HexNumber, null, out code))
                            {
                                sb.Append((char)code);
                                i += 4;
                                break;
                            }
                        }
                        sb.Append("\\u");
                        break;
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

    static string SprinkleAnsi(string screen)
    {
        string norm = screen.Replace("\r\n", "\n").Replace("\r", "\n");
        string[] lines = norm.Split('\n');
        var sb = new StringBuilder();
        for (int i = 0; i < lines.Length; i++)
        {
            string line = lines[i];
            if (line.IndexOf("Current ", StringComparison.Ordinal) >= 0)
                sb.Append("\x1b[1;37m").Append(line).Append("\x1b[0m\r\n");
            else if (line.IndexOf("% used", StringComparison.Ordinal) >= 0)
                sb.Append("\x1b[32m").Append(line).Append("\x1b[0m\r\n");
            else if (line.IndexOf("Resets ", StringComparison.Ordinal) >= 0)
                sb.Append("\x1b[90m").Append(line).Append("\x1b[0m\r\n");
            else
                sb.Append(line).Append("\r\n");
        }
        return sb.ToString();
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
            "PERCH_PROBE=" + (Environment.GetEnvironmentVariable("PERCH_PROBE") ?? ""),
            "CLAUDE_CODE_CHILD_SESSION=" + (Environment.GetEnvironmentVariable("CLAUDE_CODE_CHILD_SESSION") ?? ""),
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
            // Signed-out screen: Enter here would open a browser sign-in
            WriteOut("Select login method:\r\n\r\n > 1. Claude account with subscription\r\n   2. Anthropic Console account\r\n");
            var keys = new StringBuilder();
            while (true)
            {
                int k = ReadRawByte(hIn);
                if (k < 0) return;
                keys.Append((char)k);
                File.WriteAllText(Path.Combine(dir, "keys.txt"), keys.ToString(), Utf8NoBom);
            }
        }

        // 1) Startup banner containing "Esc to interrupt", wait for ESC (0x1b)
        WriteOut("\x1b[36mClaude Code (Fake)\x1b[0m\r\nInitializing... (Esc to interrupt)\r\n");

        while (true)
        {
            int b = ReadRawByte(hIn);
            if (b < 0) return;
            if (b == 0x1b) break;
        }

        // Print prompt containing "? for shortcuts · shift+tab to cycle"
        WriteOut("\r\n\x1b[32m> \x1b[0m\r\n\x1b[90m? for shortcuts \u00b7 shift+tab to cycle\x1b[0m\r\n");

        // 2) Read stdin until "/usage" followed by CR
        var seenIn = new StringBuilder();
        while (true)
        {
            int b = ReadRawByte(hIn);
            if (b < 0) return;
            char ch = (char)b;
            seenIn.Append(ch);
            if (ch == '\r' || ch == '\n')
            {
                string cur = seenIn.ToString();
                if (cur.IndexOf("/usage", StringComparison.Ordinal) >= 0) break;
            }
        }

        // 3) If hang mode, never print usage
        if (mode == "hang")
        {
            WriteOut("\r\nLoading usage...\r\n");
            Thread.Sleep(Timeout.Infinite);
            return;
        }

        // First print stale numbers so only the LAST occurrence is right
        string stale =
            "\r\n\x1b[1;37m Current session\x1b[0m\r\n" +
            "\x1b[31m \u2588\u2588\u2588\u2588\u2588\u2588\u2588\u2588\u2588\u2588  99% used\x1b[0m\r\n" +
            "\x1b[90m Resets 11:59pm (UTC)\x1b[0m\r\n\r\n" +
            "\x1b[1;37m Current week (all models)\x1b[0m\r\n" +
            "\x1b[31m \u2588\u2588\u2588\u2588\u2588\u2588\u2588\u2588\u2588\u2588  98% used\x1b[0m\r\n" +
            "\x1b[90m Resets Jan 1, 11pm (UTC)\x1b[0m\r\n\r\n";
        WriteOut(stale);
        Thread.Sleep(50);

        string screen = "";
        if (!string.IsNullOrEmpty(screenFile) && File.Exists(screenFile))
            screen = File.ReadAllText(screenFile, Encoding.UTF8).TrimStart('\uFEFF');
        else
            screen = Get(cfg, "screen_text", "");

        WriteOut("\x1b[2J\x1b[H" + SprinkleAnsi(screen));

        // 4) Sleep until killed
        Thread.Sleep(Timeout.Infinite);
    }
}
