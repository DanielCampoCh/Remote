//! Procesos, sesiones y permisos de Windows.
#![allow(unsafe_code)]
use std::{
    ffi::c_void,
    fs::File,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle, OwnedHandle},
    ptr::null_mut,
};

use windows::{
    Win32::{
        Foundation::*,
        Security::{Authorization::*, *},
        System::{
            Console::{STD_ERROR_HANDLE, SetStdHandle},
            Environment::*,
            JobObjects::*,
            Pipes::GetNamedPipeClientSessionId,
            RemoteDesktop::*,
            Threading::*,
        },
        UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
    },
    core::{PCWSTR, PWSTR, w},
};

fn owned(h: HANDLE) -> OwnedHandle {
    // SAFETY: quien llama entrega un identificador recién creado que nadie más cierra.
    unsafe { OwnedHandle::from_raw_handle(h.0) }
}
fn raw(h: &impl AsRawHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Sesión que usa la pantalla y el teclado físicos. `None` durante un cambio.
pub fn active_session() -> Option<u32> {
    // SAFETY: consulta sin parámetros.
    let s = unsafe { WTSGetActiveConsoleSessionId() };
    (s != u32::MAX).then_some(s)
}
/// Deja la sesión abierta y muestra la pantalla de inicio de sesión.
pub fn disconnect_session(s: u32) -> io::Result<()> {
    // SAFETY: sin punteros; solo SYSTEM o un administrador puede hacerlo.
    unsafe { WTSDisconnectSession(None, s, false) }?;
    Ok(())
}
/// Coordenadas reales aunque Windows amplíe la imagen.
pub fn real_pixels() {
    // SAFETY: ajuste del proceso, antes de crear ventanas.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}
/// Un servicio no tiene consola: su salida de errores, y la de sus procesos, va a un archivo.
pub fn log_to(path: &std::path::Path) -> io::Result<()> {
    let big = path.metadata().is_ok_and(|m| m.len() > 1024 * 1024);
    if big {
        std::fs::rename(path, path.with_extension("anterior.log"))?;
    }
    let f = File::options().append(true).create(true).open(path)?;
    // SAFETY: el identificador queda abierto mientras viva el proceso.
    unsafe { SetStdHandle(STD_ERROR_HANDLE, HANDLE(f.into_raw_handle())) }?;
    Ok(())
}
/// Sesión de Windows de quien se conectó a la tubería.
pub fn client_session(pipe: &impl AsRawHandle) -> Option<u32> {
    let mut s = 0;
    // SAFETY: tubería viva y salida local.
    unsafe { GetNamedPipeClientSessionId(raw(pipe), &mut s) }.ok()?;
    Some(s)
}

/// Al soltarlo terminan todos los procesos que contiene, también si el supervisor muere.
pub struct Job(OwnedHandle);
impl Job {
    pub fn new() -> io::Result<Self> {
        // SAFETY: estructura local con su tamaño real.
        unsafe {
            let job = owned(CreateJobObjectW(None, None)?);
            let mut l = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            l.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                raw(&job),
                JobObjectExtendedLimitInformation,
                (&raw const l).cast(),
                size_of_val(&l) as u32,
            )?;
            Ok(Self(job))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Account {
    /// La de este proceso (pruebas).
    Same,
    /// LocalService sin privilegios: puede usar la red y poco más.
    Network,
    /// El usuario que tiene abierta esa sesión, con sus permisos normales.
    User(u32),
    /// SYSTEM dentro de esa sesión.
    System(u32),
}

fn token(a: Account) -> io::Result<Option<OwnedHandle>> {
    let mut t = HANDLE::default();
    // SAFETY: todas las salidas son locales y cada identificador obtenido pasa a tener dueño.
    unsafe {
        match a {
            Account::Same => return Ok(None),
            Account::User(s) => WTSQueryUserToken(s, &mut t)?,
            Account::Network => {
                LogonUserW(
                    w!("LocalService"),
                    w!("NT AUTHORITY"),
                    None,
                    LOGON32_LOGON_SERVICE,
                    LOGON32_PROVIDER_DEFAULT,
                    &mut t,
                )?;
                let full = owned(t);
                CreateRestrictedToken(raw(&full), DISABLE_MAX_PRIVILEGE, None, None, None, &mut t)?;
            }
            Account::System(s) => {
                let mut own = HANDLE::default();
                OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE, &mut own)?;
                let own = owned(own);
                DuplicateTokenEx(
                    raw(&own),
                    TOKEN_ALL_ACCESS,
                    None,
                    SecurityAnonymous,
                    TokenPrimary,
                    &mut t,
                )?;
                let t = owned(t);
                SetTokenInformation(
                    raw(&t),
                    TokenSessionId,
                    (&raw const s).cast(),
                    size_of::<u32>() as u32,
                )?;
                return Ok(Some(t));
            }
        }
    }
    Ok(Some(owned(t)))
}

pub struct Child {
    process: OwnedHandle,
    pub input: Option<File>,
    pub output: Option<File>,
}
impl Child {
    pub fn running(&self) -> bool {
        // SAFETY: proceso vivo o terminado, pero con identificador abierto.
        unsafe { WaitForSingleObject(raw(&self.process), 0) == WAIT_TIMEOUT }
    }
}
impl Drop for Child {
    fn drop(&mut self) {
        // Al cerrarse su entrada, suelta las teclas y sale por sí mismo; si no, se le obliga.
        self.input = None;
        // SAFETY: identificador propio.
        unsafe {
            if WaitForSingleObject(raw(&self.process), 1500) == WAIT_TIMEOUT {
                let _ = TerminateProcess(raw(&self.process), 1);
            }
        }
    }
}

struct Environment(*mut c_void);
impl Drop for Environment {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: creado por `CreateEnvironmentBlock` y soltado una vez.
            let _ = unsafe { DestroyEnvironmentBlock(self.0) };
        }
    }
}

/// Arranca este mismo programa con `args` y la cuenta indicada. Solo hereda sus dos tuberías y
/// el registro de errores.
pub fn spawn(args: &str, account: Account, job: &Job) -> io::Result<Child> {
    let token = token(account)?;
    let (child_in, input) = io::pipe()?;
    let (output, child_out) = io::pipe()?;
    let err = io::stderr();
    let mut handles = vec![raw(&child_in), raw(&child_out)];
    if !raw(&err).is_invalid() && !raw(&err).0.is_null() {
        handles.push(raw(&err));
    }
    let exe = std::env::current_exe()?;
    let mut line = wide(&format!("\"{}\" {args}", exe.display()));
    let dir = wide(
        &exe.parent()
            .map_or_else(String::new, |p| p.display().to_string()),
    );
    let mut desktop = wide(match account {
        // Vacío: Windows le prepara un escritorio propio, sin acceso al de nadie.
        Account::Network => "",
        _ => r"winsta0\default",
    });
    let mut env = Environment(null_mut());
    // SAFETY: todo lo que se apunta (texto, lista de atributos, identificadores) vive hasta
    // después de `CreateProcess`, que lo copia.
    unsafe {
        for h in &handles {
            SetHandleInformation(*h, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)?;
        }
        if let Some(t) = &token {
            CreateEnvironmentBlock(&mut env.0, Some(raw(t)), false)?;
        }
        let mut size = 0;
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
        let mut list = vec![0usize; size.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(list.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(Some(list), 1, None, &mut size)?;
        UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            Some(handles.as_ptr().cast()),
            size_of_val(handles.as_slice()),
            None,
            None,
        )?;
        let mut start = STARTUPINFOEXW {
            lpAttributeList: list,
            ..Default::default()
        };
        start.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        start.StartupInfo.hStdInput = raw(&child_in);
        start.StartupInfo.hStdOutput = raw(&child_out);
        start.StartupInfo.hStdError = handles.get(2).copied().unwrap_or_default();
        if account != Account::Same {
            start.StartupInfo.lpDesktop = PWSTR(desktop.as_mut_ptr());
        }
        let flags = CREATE_NO_WINDOW
            | CREATE_SUSPENDED
            | CREATE_UNICODE_ENVIRONMENT
            | EXTENDED_STARTUPINFO_PRESENT;
        let mut info = PROCESS_INFORMATION::default();
        let line = Some(PWSTR(line.as_mut_ptr()));
        let (env, dir) = (
            (!env.0.is_null()).then_some(env.0.cast_const()),
            PCWSTR(dir.as_ptr()),
        );
        let si = (&raw const start).cast();
        let made = match &token {
            Some(t) => CreateProcessAsUserW(
                Some(raw(t)),
                None,
                line,
                None,
                None,
                true,
                flags,
                env,
                dir,
                si,
                &mut info,
            ),
            None => CreateProcessW(None, line, None, None, true, flags, env, dir, si, &mut info),
        };
        DeleteProcThreadAttributeList(list);
        for h in &handles {
            let _ = SetHandleInformation(*h, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));
        }
        made?;
        let thread = owned(info.hThread);
        let child = Child {
            process: owned(info.hProcess),
            input: Some(File::from(OwnedHandle::from(input))),
            output: Some(File::from(OwnedHandle::from(output))),
        };
        // Dentro del grupo antes de ejecutar una sola instrucción. Windows no admite en él procesos
        // de otra sesión: esos terminan porque se cierra su entrada.
        if matches!(account, Account::Same | Account::Network) {
            AssignProcessToJobObject(raw(&job.0), raw(&child.process))?;
        }
        ResumeThread(raw(&thread));
        Ok(child)
    }
}

/// Permisos de la tubería de la aplicación: quien ha iniciado sesión puede hablar con el
/// servicio, pero no crear otro extremo que lo suplante.
pub struct PipeAccess(PSECURITY_DESCRIPTOR);
// SAFETY: es un bloque de memoria de solo lectura.
unsafe impl Send for PipeAccess {}
// SAFETY: ídem.
unsafe impl Sync for PipeAccess {}
impl PipeAccess {
    pub fn new() -> io::Result<Self> {
        let mut d = PSECURITY_DESCRIPTOR::default();
        // SAFETY: texto constante y salida local.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w!("D:P(A;;FA;;;SY)(A;;FA;;;OW)(A;;0x12019b;;;IU)"),
                SDDL_REVISION_1,
                &mut d,
                None,
            )?;
        }
        Ok(Self(d))
    }
    pub fn create(
        &self,
        name: &str,
        first: bool,
    ) -> io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
        let mut a = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: false.into(),
        };
        let mut o = tokio::net::windows::named_pipe::ServerOptions::new();
        o.first_pipe_instance(first).reject_remote_clients(true);
        // SAFETY: atributos válidos durante la llamada.
        unsafe {
            o.create_with_security_attributes_raw(format!(r"\\.\pipe\{name}"), (&raw mut a).cast())
        }
    }
}
impl Drop for PipeAccess {
    fn drop(&mut self) {
        // SAFETY: memoria reservada por Windows con LocalAlloc.
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}
