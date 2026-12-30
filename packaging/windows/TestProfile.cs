// Used only after the hosted test has checked for an empty profile.
// Verify exactly the synthetic values we wrote, returning only pass or fail.
using System;
using System.Runtime.InteropServices;
using System.Text;

namespace InstallerTest {
    public static class TestProfile {
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct Credential {
            public uint Flags, Type;
            public string Target, Comment;
            public long LastWritten;
            public uint Size;
            public IntPtr Data;
            public uint Persist, Count;
            public IntPtr Attributes;
            public string Alias, User;
        }

        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern bool CredWriteW(ref Credential value, uint flags);
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern bool CredReadW(string name, uint type, uint flags, out IntPtr value);
        [DllImport("advapi32.dll")]
        private static extern void CredFree(IntPtr value);

        // A full first chunk and a continuation, then a gap and two tails.
        // None of these strings can authenticate an account.
        private static readonly string[] Names = {
            "lastfm-api-key.featherplay", "yt-cookies.featherplay",
            "yt-cookies#1.featherplay", "yt-cookies#63.featherplay", "yt-cookies#70.featherplay"
        };
        private static readonly string Id = Guid.NewGuid().ToString("N");
        private static byte[] Dummy(int index) {
            var text = "TEST" + index + "=" + Id;
            return Encoding.ASCII.GetBytes(index == 1 ? text.PadRight(2560, 'x') : text);
        }

        public static void Seed() {
            for (int i = 0; i < Names.Length; i++) {
                byte[] bytes = Dummy(i);
                var pin = GCHandle.Alloc(bytes, GCHandleType.Pinned);
                try {
                    var value = new Credential {
                        Target = Names[i], Type = 1, Persist = 2, User = "test",
                        Size = (uint)bytes.Length, Data = pin.AddrOfPinnedObject()
                    };
                    if (!CredWriteW(ref value, 0))
                        throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
                } finally {
                    pin.Free();
                }
            }
        }

        private static bool Matches(int index) {
            if (!CredReadW(Names[index], 1, 0, out var address)) return false;
            try {
                var value = Marshal.PtrToStructure<Credential>(address);
                byte[] expected = Dummy(index);
                if (value.Size != expected.Length) return false;
                for (int i = 0; i < expected.Length; i++)
                    if (Marshal.ReadByte(value.Data, i) != expected[i]) return false;
                return true;
            } finally {
                CredFree(address);
            }
        }

        public static bool Intact() {
            for (int i = 0; i < Names.Length; i++)
                if (!Matches(i)) return false;
            return true;
        }

        public static bool LegacyTailIntact() => Matches(Names.Length - 1);
    }
}
