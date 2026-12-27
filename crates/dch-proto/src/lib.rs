//! Mensajes del canal de control. Sin entrada/salida: solo tipos, límites y codificación.
#![forbid(unsafe_code)]
mod clip;
mod directory;
mod media;

pub use clip::*;
pub use directory::*;
pub use media::*;

use prost::Message as _;

/// ALPN de QUIC: cambia solo ante incompatibilidades totales.
pub const ALPN: &[u8] = b"dch-remote/1";
/// Versiones del protocolo que entiende este programa.
/// La 2 añade monitores, portapapeles y archivos; la 1 cerraría al recibirlos.
pub const VERSION_MIN: u32 = 2;
pub const VERSION_MAX: u32 = 2;
/// Tamaño máximo de un mensaje de control. Lo que lo supere cierra la conexión.
pub const MAX_MESSAGE: usize = 64 * 1024;
/// Longitud máxima, en caracteres, del nombre que declara un equipo.
pub const MAX_NAME: usize = 64;

#[derive(Clone, PartialEq, prost::Message)]
pub struct Envelope {
    #[prost(
        oneof = "Body",
        tags = "1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16"
    )]
    pub body: Option<Body>,
}

#[derive(Clone, PartialEq, prost::Oneof)]
pub enum Body {
    #[prost(message, tag = "1")]
    Hello(Hello),
    #[prost(message, tag = "2")]
    HelloAck(HelloAck),
    /// OPAQUE, primer mensaje (controlador a equipo).
    #[prost(bytes, tag = "3")]
    AuthStart(Vec<u8>),
    /// OPAQUE, segundo mensaje (equipo a controlador).
    #[prost(bytes, tag = "4")]
    AuthResponse(Vec<u8>),
    /// OPAQUE, tercer mensaje (controlador a equipo).
    #[prost(bytes, tag = "5")]
    AuthFinish(Vec<u8>),
    /// Contraseña correcta; falta que acepte el usuario local.
    #[prost(message, tag = "6")]
    AwaitingConsent(Empty),
    #[prost(message, tag = "7")]
    SessionState(SessionState),
    #[prost(uint64, tag = "8")]
    Ping(u64),
    #[prost(uint64, tag = "9")]
    Pong(u64),
    #[prost(message, tag = "10")]
    Input(InputEvent),
    /// Fotogramas ya tratados, hasta este número inclusive.
    #[prost(uint32, tag = "11")]
    FrameAck(u32),
    /// El receptor no puede seguir decodificando y necesita una imagen completa.
    #[prost(message, tag = "12")]
    RequestKeyframe(Empty),
    /// Monitores del equipo asistido. Se repite cuando cambian.
    #[prost(message, tag = "13")]
    Screens(Screens),
    /// Nombre del monitor que se quiere ver.
    #[prost(string, tag = "14")]
    SelectScreen(String),
    #[prost(message, tag = "15")]
    Clip(Clip),
    /// Ir a la pantalla de inicio de sesión para entrar con otro usuario.
    #[prost(message, tag = "16")]
    SwitchUser(Empty),
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Screens {
    #[prost(message, repeated, tag = "1")]
    pub list: Vec<Screen>,
}
#[derive(Clone, PartialEq, prost::Message)]
pub struct Screen {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(sint32, tag = "2")]
    pub left: i32,
    #[prost(sint32, tag = "3")]
    pub top: i32,
    #[prost(uint32, tag = "4")]
    pub width: u32,
    #[prost(uint32, tag = "5")]
    pub height: u32,
    #[prost(bool, tag = "6")]
    pub primary: bool,
    /// Es el que se está enviando.
    #[prost(bool, tag = "7")]
    pub current: bool,
}

/// Entrada ordenada. Los movimientos simples van aparte, en datagramas (`Pointer`).
#[derive(Clone, Copy, PartialEq, prost::Message)]
pub struct InputEvent {
    #[prost(oneof = "Input", tags = "1, 2, 3, 4")]
    pub input: Option<Input>,
}

#[derive(Clone, Copy, PartialEq, prost::Oneof)]
pub enum Input {
    #[prost(message, tag = "1")]
    Key(Key),
    #[prost(message, tag = "2")]
    Button(Button),
    #[prost(message, tag = "3")]
    Wheel(Wheel),
    /// Soltar todo: el visor perdió el foco.
    #[prost(message, tag = "4")]
    ReleaseAll(Empty),
}

/// Tecla física, por su código de exploración (juego 1).
#[derive(Clone, Copy, PartialEq, prost::Message)]
pub struct Key {
    #[prost(uint32, tag = "1")]
    pub scan: u32,
    #[prost(bool, tag = "2")]
    pub extended: bool,
    #[prost(bool, tag = "3")]
    pub down: bool,
}

/// El clic lleva su propia posición: perder un datagrama no puede hacer pulsar en otro sitio.
#[derive(Clone, Copy, PartialEq, prost::Message)]
pub struct Button {
    /// 0 izquierdo, 1 derecho, 2 central, 3 y 4 laterales.
    #[prost(uint32, tag = "1")]
    pub button: u32,
    #[prost(bool, tag = "2")]
    pub down: bool,
    #[prost(uint32, tag = "3")]
    pub x: u32,
    #[prost(uint32, tag = "4")]
    pub y: u32,
    /// Último movimiento enviado; los datagramas anteriores ya no se aplican.
    #[prost(uint32, tag = "5")]
    pub seq: u32,
}

/// Desplazamiento en unidades de Windows: 120 por paso. Positivo es arriba o derecha.
#[derive(Clone, Copy, PartialEq, prost::Message)]
pub struct Wheel {
    #[prost(sint32, tag = "1")]
    pub dx: i32,
    #[prost(sint32, tag = "2")]
    pub dy: i32,
    #[prost(uint32, tag = "3")]
    pub x: u32,
    #[prost(uint32, tag = "4")]
    pub y: u32,
    #[prost(uint32, tag = "5")]
    pub seq: u32,
}

#[derive(Clone, Copy, PartialEq, prost::Message)]
pub struct Empty {}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Hello {
    #[prost(uint32, tag = "1")]
    pub version_min: u32,
    #[prost(uint32, tag = "2")]
    pub version_max: u32,
    /// Texto declarado por el otro extremo: **no** está verificado.
    #[prost(string, tag = "3")]
    pub device_name: String,
    #[prost(uint32, tag = "4")]
    pub requested_permissions: u32,
}

#[derive(Clone, Copy, PartialEq, prost::Message)]
pub struct HelloAck {
    #[prost(uint32, tag = "1")]
    pub version: u32,
}

/// Permisos vigentes. El primero que llega indica que la sesión está activa.
#[derive(Clone, Copy, PartialEq, prost::Message)]
pub struct SessionState {
    #[prost(uint32, tag = "1")]
    pub permissions: u32,
    #[prost(bool, tag = "2")]
    pub paused: bool,
}

/// Motivo de cierre, enviado como código de aplicación de QUIC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum CloseCode {
    Finished = 0,
    Protocol = 1,
    Incompatible = 2,
    /// El detalle indica los segundos de espera.
    RateLimited = 3,
    WrongPassword = 4,
    Denied = 5,
    ConsentTimeout = 6,
    Busy = 7,
    Idle = 8,
    MaxDuration = 9,
    HandshakeTimeout = 10,
    Internal = 11,
}

impl CloseCode {
    pub fn from_u64(v: u64) -> Option<Self> {
        use CloseCode::*;
        [
            Finished,
            Protocol,
            Incompatible,
            RateLimited,
            WrongPassword,
            Denied,
            ConsentTimeout,
            Busy,
            Idle,
            MaxDuration,
            HandshakeTimeout,
            Internal,
        ]
        .into_iter()
        .find(|c| *c as u64 == v)
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProtoError {
    #[error("mensaje demasiado grande: {0} bytes")]
    TooLarge(usize),
    #[error("mensaje ilegible")]
    Malformed,
}

/// Codifica un mensaje con su longitud (u32 little-endian) delante.
pub fn encode(body: Body) -> Result<Vec<u8>, ProtoError> {
    let env = Envelope { body: Some(body) };
    let len = env.encoded_len();
    if len > MAX_MESSAGE {
        return Err(ProtoError::TooLarge(len));
    }
    let mut out = Vec::with_capacity(4 + len);
    out.extend_from_slice(&(len as u32).to_le_bytes());
    env.encode(&mut out).map_err(|_| ProtoError::Malformed)?;
    Ok(out)
}

/// Extrae el primer mensaje completo de `buf`. `None` si faltan bytes.
/// La longitud se valida antes de esperar o reservar memoria para el contenido.
pub fn decode(buf: &mut Vec<u8>) -> Result<Option<Body>, ProtoError> {
    let Some(head) = buf.first_chunk::<4>() else {
        return Ok(None);
    };
    let len = u32::from_le_bytes(*head) as usize;
    if len > MAX_MESSAGE {
        return Err(ProtoError::TooLarge(len));
    }
    let Some(raw) = buf.get(4..4 + len) else {
        return Ok(None);
    };
    let env = Envelope::decode(raw).map_err(|_| ProtoError::Malformed)?;
    buf.drain(..4 + len);
    env.body.map(Some).ok_or(ProtoError::Malformed)
}

/// Mayor versión común, si existe.
pub fn negotiate(min: u32, max: u32) -> Option<u32> {
    let v = max.min(VERSION_MAX);
    (min <= max && v >= min.max(VERSION_MIN)).then_some(v)
}

/// Limpia un nombre recibido para mostrarlo en la ventana de consentimiento: quita caracteres
/// de control, invisibles y de dirección de texto, que permitirían falsear lo que se lee.
pub fn sanitize_name(s: &str) -> String {
    let hidden = |c: char| matches!(c, '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}');
    let clean: String = s
        .chars()
        .filter(|c| !c.is_control() && !hidden(*c))
        .take(MAX_NAME)
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        "(sin nombre)".into()
    } else {
        clean.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ida_y_vuelta_por_trozos() {
        let a = Body::Hello(Hello {
            version_min: 1,
            version_max: 3,
            device_name: "Óscar".into(),
            requested_permissions: 5,
        });
        let bytes = [encode(a.clone()).unwrap(), encode(Body::Ping(9)).unwrap()].concat();
        let (mut buf, mut got) = (vec![], vec![]);
        for b in bytes {
            buf.push(b);
            while let Some(m) = decode(&mut buf).unwrap() {
                got.push(m)
            }
        }
        assert_eq!(got, [a, Body::Ping(9)]);
        assert!(buf.is_empty());
    }

    #[test]
    fn rechaza_longitud_excesiva_sin_esperar_datos() {
        assert_eq!(
            decode(&mut u32::MAX.to_le_bytes().to_vec()),
            Err(ProtoError::TooLarge(u32::MAX as usize))
        );
        assert!(encode(Body::AuthStart(vec![0; MAX_MESSAGE])).is_err());
    }

    #[test]
    fn rechaza_basura_y_mensajes_vacios() {
        assert_eq!(decode(&mut vec![0, 0, 0, 0]), Err(ProtoError::Malformed));
        assert_eq!(
            decode(&mut vec![2, 0, 0, 0, 0xFF, 0xFF]),
            Err(ProtoError::Malformed)
        );
    }

    /// Regresión: una etiqueta declarada sin variante provocaba un pánico a distancia.
    #[test]
    fn todas_las_etiquetas_desconocidas_se_rechazan() {
        for tag in 0..=2000u32 {
            for wire in 0..8 {
                let mut key = tag << 3 | wire;
                let mut body = vec![];
                while key >= 0x80 {
                    body.push(key as u8 | 0x80);
                    key >>= 7
                }
                body.push(key as u8);
                body.extend([0, 0, 0, 0, 0, 0, 0, 0]);
                let mut buf = (body.len() as u32).to_le_bytes().to_vec();
                buf.extend(body);
                let _ = decode(&mut buf);
            }
        }
    }

    /// Entradas pseudoaleatorias: nunca debe entrar en pánico.
    #[test]
    fn datos_arbitrarios_no_provocan_panico() {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..200_000 {
            let mut body = vec![];
            for _ in 0..(x % 40) {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                body.push(x as u8)
            }
            x = x.wrapping_add(0x1234_5678_9ABC_DEF1);
            let mut buf = (body.len() as u32).to_le_bytes().to_vec();
            buf.extend(body);
            let _ = decode(&mut buf);
        }
    }

    #[test]
    fn negociacion_de_version() {
        assert_eq!(negotiate(2, 2), Some(2));
        assert_eq!(negotiate(1, 9), Some(2));
        assert_eq!(negotiate(1, 1), None);
        assert_eq!(negotiate(3, 9), None);
        assert_eq!(negotiate(0, 0), None);
        assert_eq!(negotiate(1, 0), None);
    }

    #[test]
    fn nombres_enganosos() {
        assert_eq!(sanitize_name("Ana\u{202E}\n\u{200B}PC"), "AnaPC");
        assert_eq!(sanitize_name(" \u{200B}\t"), "(sin nombre)");
        assert_eq!(sanitize_name(&"ñ".repeat(500)).chars().count(), MAX_NAME);
    }
}
