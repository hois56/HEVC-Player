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
