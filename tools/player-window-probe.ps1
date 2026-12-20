# Detect a visible top-level player window independently of its UI toolkit.
if (!('PlayerWindowProbe' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class PlayerWindowProbe {
    delegate bool Callback(IntPtr window, IntPtr data);
    [DllImport("user32")] static extern bool EnumWindows(Callback cb,IntPtr data);
    [DllImport("user32")] static extern bool EnumChildWindows(IntPtr parent,Callback cb,IntPtr data);
    [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr w,StringBuilder s,int n);
    public static bool HasVideoSurface(IntPtr parent){
        bool found=false;
        EnumChildWindows(parent,(w,d)=>{
            var name=new StringBuilder(256); GetClassName(w,name,256);
            if(name.ToString().StartsWith("VLC",StringComparison.OrdinalIgnoreCase) && IsWindowVisible(w)){found=true;return false;}
            return true;
        },IntPtr.Zero);
        return found;
    }
    [DllImport("user32")] static extern bool IsWindowVisible(IntPtr w);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
    [DllImport("user32", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr w,StringBuilder s,int n);
    [DllImport("user32")] public static extern bool PostMessage(IntPtr w,uint m,IntPtr wp,IntPtr lp);
    [DllImport("user32")] static extern IntPtr GetLastActivePopup(IntPtr w);
    [DllImport("user32")] static extern bool GetClientRect(IntPtr w,out Rect rect);
    [DllImport("user32")] static extern int GetDpiForWindow(IntPtr w);
    [DllImport("user32")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32",CharSet=CharSet.Unicode)] static extern IntPtr SendMessageTimeoutW(
        IntPtr w,uint msg,IntPtr count,StringBuilder text,uint flags,uint timeout,out IntPtr result);
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int left,top,right,bottom; }
    public static string ReadHelp(IntPtr main,bool keyboard) {
        if (keyboard) PostMessage(main,0x100,(IntPtr)0x70,(IntPtr)1); // F1
        else {
            var old=SetThreadDpiAwarenessContext((IntPtr)(-4));
            try {
                Rect r;
                if (!GetClientRect(main,out r)) throw new Exception("Player window not found");
                int dpi=GetDpiForWindow(main);
                var point=(IntPtr)((18*dpi/96<<16)|(r.right-24*dpi/96));
                PostMessage(main,0x201,(IntPtr)1,point);
                PostMessage(main,0x202,IntPtr.Zero,point);
            } finally { SetThreadDpiAwarenessContext(old); }
        }
        for (int i=0;i<150;i++) {
            System.Threading.Thread.Sleep(20);
            var dialog=GetLastActivePopup(main);
            if (dialog==main || !IsWindowVisible(dialog)) continue;
            var body=new StringBuilder(2048);
            EnumChildWindows(dialog,(w,d)=>{
                var name=new StringBuilder(32);
                GetClassName(w,name,name.Capacity);
                if (!IsWindowVisible(w) || name.ToString()!="Static") return true;
                IntPtr length;
                SendMessageTimeoutW(w,0xD,(IntPtr)body.Capacity,body,2,500,out length);
                return body.Length==0;
            },IntPtr.Zero);
            if (body.Length==0) continue;
            PostMessage(dialog,0x10,IntPtr.Zero,IntPtr.Zero);
            for (int n=0;n<100 && IsWindowVisible(dialog);n++) System.Threading.Thread.Sleep(10);
            return body.ToString();
        }
        throw new Exception("Help dialog did not appear");
    }
    public static IntPtr Find(int id) {
        var result=IntPtr.Zero;
        EnumWindows((w,d)=>{
            uint pid; GetWindowThreadProcessId(w,out pid);
            if(pid!=id || !IsWindowVisible(w)) return true;
            var title=new StringBuilder(512); GetWindowText(w,title,512);
            if(!title.ToString().Contains("HEVC")) return true;
            result=w;return false;
        },IntPtr.Zero);
        return result;
    }
}
'@
}
