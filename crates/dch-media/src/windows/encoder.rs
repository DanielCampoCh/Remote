//! H.264 con Media Foundation: primero la GPU y, si no se puede, el codificador de Windows.
use std::mem::ManuallyDrop;

use windows::{
    Win32::{
        Foundation::*, Graphics::Direct3D11::*, Media::MediaFoundation::*, System::Com::*,
        System::Variant::VARIANT,
    },
    core::{GUID, Interface, PWSTR, Result},
};

/// Imagen NV12 por codificar.
pub enum Picture<'a> {
    Gpu(&'a ID3D11Texture2D),
    Cpu(&'a [u8]),
}

pub struct Encoder {
    mft: IMFTransform,
    api: ICodecAPI,
    /// Solo en codificadores por hardware, que son asíncronos.
    events: Option<IMFMediaEventGenerator>,
    room: u32,
    frame: i64,
    fps: u32,
    pub max_fps: u32,
    pub name: String,
}

fn pack(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

fn media_type(sub: &GUID, (w, h): (u32, u32), fps: u32) -> Result<IMFMediaType> {
    // SAFETY: atributos sobre un objeto recién creado.
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        Ok(t)
    }
}

fn list(hardware: bool) -> Result<Vec<IMFActivate>> {
    let out = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let kind = if hardware {
        MFT_ENUM_FLAG_HARDWARE
    } else {
        MFT_ENUM_FLAG_SYNCMFT
    };
    let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
    // SAFETY: Windows reserva la lista; se lee cada elemento una vez y se libera la reserva.
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            kind | MFT_ENUM_FLAG_SORTANDFILTER,
            None,
            Some(&out),
            &mut p,
            &mut n,
        )?;
        if p.is_null() {
            return Ok(vec![]);
        }
        let v = (0..n as usize)
            .filter_map(|i| std::ptr::read(p.add(i)))
            .collect();
        CoTaskMemFree(Some(p.cast()));
        Ok(v)
    }
}

fn name_of(a: &IMFActivate) -> String {
    let (mut p, mut n) = (PWSTR::null(), 0);
    // SAFETY: cadena reservada por Windows, copiada y liberada aquí.
    unsafe {
        if a.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut p, &mut n)
            .is_err()
        {
            return "?".into();
        }
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}

impl Encoder {
    /// Un codificador concreto, por posición en la lista de Windows.
    #[cfg(feature = "diagnostico")]
    pub fn nth(
        dev: &ID3D11Device,
        hardware: bool,
        n: usize,
        size: (u32, u32),
    ) -> Option<(String, Result<Self>)> {
        let a = list(hardware).ok()?.into_iter().nth(n)?;
        let name = name_of(&a);
        let e = Self::configure(&a, hardware, dev, size, 30, 8_000_000, name.clone());
        Some((name, e))
    }

    /// Sin `gpu` solo se prueban los codificadores por software.
    pub fn open(
        dev: &ID3D11Device,
        gpu: bool,
        size: (u32, u32),
        fps: u32,
        bitrate: u32,
    ) -> Result<Self> {
        let mut last = MF_E_TOPO_CODEC_NOT_FOUND.into();
        for hardware in [true, false].into_iter().filter(|h| gpu || !h) {
            for a in list(hardware)? {
                let name = name_of(&a);
                match Self::configure(&a, hardware, dev, size, fps, bitrate, name.clone()) {
                    Ok(e) => return Ok(e),
                    Err(e) => {
                        tracing::debug!("codificador {name} descartado: {e}");
                        last = e
                    }
                }
            }
        }
        Err(last)
    }

    fn configure(
        a: &IMFActivate,
        hardware: bool,
        dev: &ID3D11Device,
        size: (u32, u32),
        fps: u32,
        bitrate: u32,
        name: String,
    ) -> Result<Self> {
        // Por software, 60 FPS a alta resolución ahogaría a equipos modestos.
        let fps = if hardware { fps } else { fps.min(30) };
        // SAFETY: objetos COM locales; el gestor de dispositivo queda retenido por el MFT.
        unsafe {
            let mft: IMFTransform = a.ActivateObject()?;
            let mut events = None;
            if hardware {
                mft.GetAttributes()?
                    .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                events = Some(mft.cast()?);
                let (mut token, mut manager) = (0, None);
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                let manager = manager.ok_or(E_FAIL)?;
                manager.ResetDevice(dev, token)?;
                mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
            }
            let api: ICodecAPI = mft.cast()?;
            let cbr = eAVEncCommonRateControlMode_CBR.0 as u32;
            for (id, value, what) in [
                (
                    &CODECAPI_AVEncCommonRateControlMode,
                    VARIANT::from(cbr),
                    "CBR",
                ),
                (
                    &CODECAPI_AVEncCommonMeanBitRate,
                    VARIANT::from(bitrate),
                    "bitrate",
                ),
                (
                    &CODECAPI_AVEncMPVDefaultBPictureCount,
                    VARIANT::from(0u32),
                    "sin fotogramas B",
                ),
                (
                    &CODECAPI_AVEncMPVGOPSize,
                    VARIANT::from(fps * 3600),
                    "intervalo de claves",
                ),
                (
                    &CODECAPI_AVLowLatencyMode,
                    VARIANT::from(true),
                    "baja latencia",
                ),
            ] {
                if let Err(e) = api.SetValue(id, &value) {
                    tracing::debug!("{name}: opción no admitida ({what}): {e}")
                }
            }
            let o = media_type(&MFVideoFormat_H264, size, fps)?;
            o.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            o.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            mft.SetOutputType(0, &o, 0)?;
            mft.SetInputType(0, &media_type(&MFVideoFormat_NV12, size, fps)?, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(Self {
                mft,
                api,
                events,
                room: 0,
                frame: 0,
                fps,
                max_fps: fps,
                name,
            })
        }
    }

    /// ¿Admite otro fotograma ahora?
    pub fn accepts(&mut self) -> Result<bool> {
        Ok(self.events.is_none() || self.room > 0)
    }

    pub fn push(&mut self, p: Picture<'_>, key: bool) -> Result<()> {
        // SAFETY: la textura vive en el conversor y no se reutiliza hasta que salga su resultado.
        // Los bytes se copian a un búfer reservado con su misma longitud.
        unsafe {
            if key {
                self.api
                    .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32))?;
            }
            let step = 10_000_000 / self.fps as i64;
            let b = match p {
                Picture::Gpu(t) => {
                    let b = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, t, 0, false)?;
                    b.SetCurrentLength(b.GetMaxLength()?)?;
                    b
                }
                Picture::Cpu(d) => {
                    let b = MFCreateMemoryBuffer(d.len() as u32)?;
                    let mut to = std::ptr::null_mut();
                    b.Lock(&mut to, None, None)?;
                    std::ptr::copy_nonoverlapping(d.as_ptr(), to, d.len());
                    b.Unlock()?;
                    b.SetCurrentLength(d.len() as u32)?;
                    b
                }
            };
            let s = MFCreateSample()?;
            s.AddBuffer(&b)?;
            s.SetSampleTime(self.frame * step)?;
            s.SetSampleDuration(step)?;
            self.frame += 1;
            self.room = self.room.saturating_sub(1);
            self.mft.ProcessInput(0, &s, 0)
        }
    }

    /// Siguiente fotograma codificado: (es clave, H.264).
    pub fn poll(&mut self) -> Result<Option<(bool, Vec<u8>)>> {
        let Some(ev) = self.events.clone() else {
            return self.pull();
        };
        loop {
            // SAFETY: consulta sin espera sobre un generador vivo.
            match unsafe { ev.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(e) => {
                    // SAFETY: suceso recién recibido.
                    let t = unsafe { e.GetType()? } as i32;
                    if t == METransformNeedInput.0 {
                        self.room += 1
                    } else if t == METransformHaveOutput.0
                        && let Some(o) = self.pull()?
                    {
                        return Ok(Some(o));
                    }
                }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }

    fn pull(&self) -> Result<Option<(bool, Vec<u8>)>> {
        // SAFETY: `ProcessOutput` recibe una muestra propia o la entrega él; en ambos casos se
        // recupera con `take` y se libera una sola vez. El búfer se copia mientras está bloqueado.
        unsafe {
            let info = self.mft.GetOutputStreamInfo(0)?;
            let mut sample = None;
            if info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0 {
                let s = MFCreateSample()?;
                s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1 << 22))?)?;
                sample = Some(s);
            }
            let mut b = [MFT_OUTPUT_DATA_BUFFER {
                pSample: ManuallyDrop::new(sample),
                ..Default::default()
            }];
            let mut status = 0;
            let r = self.mft.ProcessOutput(0, &mut b, &mut status);
            let [b] = &mut b;
            let sample = ManuallyDrop::take(&mut b.pSample);
            ManuallyDrop::drop(&mut b.pEvents);
            match r {
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let t = self.mft.GetOutputAvailableType(0, 0)?;
                    self.mft.SetOutputType(0, &t, 0)?;
                    return Ok(None);
                }
                r => r?,
            }
            let sample = sample.ok_or(E_FAIL)?;
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut p, None, Some(&mut n))?;
            let data = std::slice::from_raw_parts(p, n as usize).to_vec();
            buffer.Unlock()?;
            let key = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
            Ok(Some((key, data)))
        }
    }
}
