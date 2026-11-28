using System;
using System.Diagnostics;
using System.IO;
using System.Text;
using System.Security.Cryptography;
using System.Threading;
using System.Windows.Forms;

internal static class WA2Launcher {
#if TIER8
    const string Scale = "8";
#elif TIER4
    const string Scale = "4";
#else
    const string Scale = "2";
#endif
    [STAThread]
    static int Main(string[] args) {
        bool check = args.Length == 1 && args[0] == "--check";
        try {
            string root = AppDomain.CurrentDomain.BaseDirectory;
            string bin = Path.Combine(root, "runtime"), data = Path.Combine(root, "data");
            string engine = Path.Combine(bin, "wa2-native.exe"), profile = Path.Combine(root, "profile");
            foreach (string file in new[]{"wa2-native.exe","SDL2.dll","freetype.dll","ffmpeg.exe","ffprobe.exe","fonts/manifest.tsv"})
                if (!File.Exists(Path.Combine(bin,file))) throw new IOException("缺少运行组件 runtime/" + file);
            foreach (string tree in new[]{"bg","font","script","script_cn","bgm","se","voice","movie","bg_"+Scale+"x","bg_cn_"+Scale+"x","sprite_"+Scale+"x"})
                if (!Directory.Exists(Path.Combine(data,tree))) throw new IOException("缺少 data/" + tree + "。请把公共素材包和 "+Scale+"x 素材包解压到启动器所在目录。");
            if (check) return 0;
            string id;
            using(var sha=SHA256.Create()) id=BitConverter.ToString(sha.ComputeHash(Encoding.UTF8.GetBytes(Path.GetFullPath(profile).ToUpperInvariant()))).Replace("-","");
            bool first;
            using(var single=new Mutex(true, @"Local\WA2-"+id,out first)) {
                if (!first) throw new IOException("这套游戏已打开。请保存并退出，再切换画质。");
                Directory.CreateDirectory(profile);
                var p=new ProcessStartInfo(engine,"title 1001"); p.WorkingDirectory=bin; p.UseShellExecute=false; p.CreateNoWindow=true;
                p.RedirectStandardOutput=true;p.RedirectStandardError=true;p.StandardOutputEncoding=Encoding.UTF8;p.StandardErrorEncoding=Encoding.UTF8;
                p.EnvironmentVariables["WA2_DATA"]=data; p.EnvironmentVariables["WA2_USER_DIR"]=profile;p.EnvironmentVariables["WA2_INI"]=Path.Combine(profile,"wa2.ini");
                p.EnvironmentVariables["WA2_LANG"]="cn";p.EnvironmentVariables["WA2_ART_SCALE"]=Scale;p.EnvironmentVariables["WA2_RENDER_SCALE"]=Scale;
                p.EnvironmentVariables["SDL_AUDIODRIVER"]="wasapi";
                foreach(string k in new[]{"WA2_AUTO","WA2_AUTO_TEXT","WA2_TITLE_AUTO"})p.EnvironmentVariables.Remove(k);
                var path=Path.Combine(root,"Last-"+Scale+"x.log");
                using(var log=TextWriter.Synchronized(new StreamWriter(path,false,new UTF8Encoding(false)) {AutoFlush=true}))
                using(var game=new Process()) {
                    game.StartInfo=p;
                    DataReceivedEventHandler record=delegate(object o,DataReceivedEventArgs e){if(e.Data!=null) log.WriteLine(e.Data);};
                    game.OutputDataReceived+=record;game.ErrorDataReceived+=record;
                    game.Start();game.BeginOutputReadLine();game.BeginErrorReadLine();game.WaitForExit();
                    if(game.ExitCode!=0) throw new IOException("游戏退出码 "+game.ExitCode+"。详情见 "+path);
                }
            }
            return 0;
        } catch(Exception e) {
            if(!check) MessageBox.Show(e.Message,"WHITE ALBUM 2 · "+Scale+"x",MessageBoxButtons.OK,MessageBoxIcon.Error);
            return 1;
        }
    }
}
