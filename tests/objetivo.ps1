# Ventana propia que recibe los clics y teclas de tests/control.mjs. Se cierra sola.
Add-Type -AssemblyName System.Windows.Forms,System.Drawing
Add-Type 'using System;using System.Runtime.InteropServices;public class N{[DllImport("user32.dll")]public static extern bool SetProcessDPIAware();[DllImport("user32.dll")]public static extern IntPtr WindowFromPoint(System.Drawing.Point p);[DllImport("user32.dll",CharSet=CharSet.Unicode)]public static extern int GetClassNameW(IntPtr h,System.Text.StringBuilder s,int n);}' -ReferencedAssemblies System.Drawing
[void][N]::SetProcessDPIAware()
$say={param($t)[Console]::Out.WriteLine($t);[Console]::Out.Flush()}
$s=[Windows.Forms.Screen]::PrimaryScreen.Bounds;$home0=[Windows.Forms.Cursor]::Position
$f=New-Object Windows.Forms.Form -Property @{Text='DCH: ventana de prueba (se cierra sola)';TopMost=$true;StartPosition='Manual';ShowInTaskbar=$false;KeyPreview=$true;BackColor=[Drawing.Color]::FromArgb(96,224,224);Size=(New-Object Drawing.Size 400,300);Location=(New-Object Drawing.Point ([int]($s.Width*0.3)-200),([int]($s.Height*0.5)-150))}
$b=New-Object Windows.Forms.Panel -Property @{BackColor=[Drawing.Color]::Black;Size=(New-Object Drawing.Size 20,20);Top=5};$f.Controls.Add($b)
$f.Add_MouseDown({param($o,$e)&$say "CLIC $($e.Button) $($e.X),$($e.Y)"});$f.Add_MouseUp({param($o,$e)&$say "SUELTA $($e.Button)"})
$f.Add_KeyDown({param($o,$e)&$say "TECLA $($e.KeyCode)"})
$move=New-Object Windows.Forms.Timer -Property @{Interval=15};$move.Add_Tick({$b.Left=($b.Left+7)%360});$move.Start()
$end=New-Object Windows.Forms.Timer -Property @{Interval=55000};$end.Add_Tick({$f.Close()});$end.Start()
# Se comprueba cuando ya está dibujada: si algo la tapa, no se pulsa nada.
$look=New-Object Windows.Forms.Timer -Property @{Interval=600};$look.Add_Tick({$look.Stop();$c=$f.PointToScreen((New-Object Drawing.Point 192,130));$g=$f.CreateGraphics();$o=[N]::WindowFromPoint($c)
 if($o -ne $f.Handle){$n=New-Object Text.StringBuilder 200;[void][N]::GetClassNameW($o,$n,200);&$say "TAPADA por $n en $c, pantalla $s"}else{&$say "LISTA $($c.X) $($c.Y) $($s.Width) $($s.Height) $($g.DpiX/96)"}})
$f.Add_Shown({$look.Start()})
[void]$f.ShowDialog();[Windows.Forms.Cursor]::Position=$home0
