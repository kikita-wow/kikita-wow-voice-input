//! Микрофоны и запись через WASAPI.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::Win32::System::Diagnostics::Debug::Beep;

use super::{err, init_thread, wide};
use crate::platform::{Microphone, Tone};
use crate::speech::RATE;
use crate::{Res, log};

const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// Включённые микрофоны: тот же список и те же имена, что в «Параметры > Звук > Ввод».
/// Старые интерфейсы (MME, DirectSound) показали бы каждый по нескольку раз.
pub fn microphones() -> Res<Vec<Microphone>> {
    let list = || -> windows::core::Result<Vec<Microphone>> {
        unsafe {
            let all = enumerator()?.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            let mut out = Vec::new();
            for i in 0..all.GetCount()? {
                let device = all.Item(i)?;
                let raw = device.GetId()?;
                let id = raw.to_string().unwrap_or_default();
                CoTaskMemFree(Some(raw.0 as _));
                let name = device
                    .OpenPropertyStore(STGM_READ)?
                    .GetValue(&PKEY_Device_FriendlyName)?
                    .to_string();
                out.push(Microphone { id, name });
            }
            Ok(out)
        }
    };
    list().map_err(|e| err("Список микрофонов", e))
}

/// Идущая запись: моно, 16 кГц.
pub struct Recorder {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Res<Vec<f32>>>>,
    samples: Arc<Mutex<Vec<f32>>>,
}

impl Recorder {
    /// Возвращается, когда запись уже пошла. Пустой `mic` означает микрофон по умолчанию.
    pub fn start(mic: &str) -> Res<Recorder> {
        let stop = Arc::new(AtomicBool::new(false));
        let samples = Arc::new(Mutex::new(Vec::new()));
        let published = samples.clone();
        let (ready, started) = mpsc::channel();
        let (flag, mic) = (stop.clone(), mic.to_string());
        let thread = std::thread::spawn(move || {
            init_thread();
            capture(&mic, &flag, &ready, &published).map_err(|e| {
                let text = if e.code() == E_ACCESSDENIED {
                    "Windows не даёт доступ к микрофону: Параметры > Конфиденциальность > Микрофон"
                        .to_string()
                } else {
                    err("Микрофон не записывает", e)
                };
                let _ = ready.send(Err(text.clone()));
                text
            })
        });
        started
            .recv()
            .unwrap_or_else(|_| Err("Микрофон не записывает".into()))?;
        Ok(Recorder {
            stop,
            thread: Some(thread),
            samples,
        })
    }

    pub fn samples(&self) -> Arc<Mutex<Vec<f32>>> {
        self.samples.clone()
    }

    pub fn finish(mut self) -> Res<Vec<f32>> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread
            .take()
            .and_then(|t| t.join().ok())
            .unwrap_or_else(|| Err("Запись прервана".into()))
    }
}

/// Брошенная запись (в том числе при панике) не оставляет микрофон открытым.
impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn capture(
    mic: &str,
    stop: &AtomicBool,
    ready: &mpsc::Sender<Res<()>>,
    published: &Mutex<Vec<f32>>,
) -> windows::core::Result<Vec<f32>> {
    unsafe {
        let all = enumerator()?;
        let chosen = if mic.is_empty() {
            None
        } else {
            all.GetDevice(&wide(mic)).ok()
        };
        let chosen = chosen.filter(|d| d.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE));
        let device = match chosen {
            Some(d) => d,
            None => {
                if !mic.is_empty() {
                    log("выбранный микрофон отключён, пишу с микрофона по умолчанию");
                }
                all.GetDefaultAudioEndpoint(eCapture, eConsole)?
            }
        };
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
            nChannels: 1,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 4,
            nBlockAlign: 4,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        // Частоту и каналы приводит сама Windows, поэтому подходит любой микрофон.
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 5_000_000, 0, &format, None)?;
        let source: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let _ = ready.send(Ok(()));

        let mut pcm = Vec::with_capacity(RATE as usize * 10);
        loop {
            let last = stop.load(Ordering::Relaxed);
            while source.GetNextPacketSize()? > 0 {
                let before = pcm.len();
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                source.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    pcm.resize(pcm.len() + frames as usize, 0.0);
                } else {
                    pcm.extend_from_slice(std::slice::from_raw_parts(
                        data as *const f32,
                        frames as usize,
                    ));
                }
                source.ReleaseBuffer(frames)?;
                published.lock().unwrap().extend_from_slice(&pcm[before..]);
            }
            if last {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        client.Stop()?;
        Ok(pcm)
    }
}

pub fn play(tone: Tone) {
    let (hz, ms) = match tone {
        Tone::Start => (880, 60),
        Tone::Stop => (660, 60),
        Tone::Error => (240, 220),
    };
    std::thread::spawn(move || unsafe {
        let _ = Beep(hz, ms);
    });
}
