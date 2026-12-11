use rosemary_core::DownloadSoundOptions;

#[cfg(windows)]
pub(crate) fn play(options: DownloadSoundOptions) -> Result<(), String> {
    playback::play(options).map_err(|error| format!("알림음을 재생하지 못했습니다. {error}"))
}

#[cfg(not(windows))]
pub(crate) fn play(_: DownloadSoundOptions) -> Result<(), String> {
    Err("다운로드 완료 알림음은 Windows에서 지원합니다.".into())
}

#[cfg(windows)]
mod playback {
    use rosemary_core::{DownloadSound, DownloadSoundOptions};
    use std::{f64::consts::TAU, sync::Mutex};
    use windows::{
        Media::{Core::MediaSource, Playback::MediaPlayer},
        Storage::{
            StorageFile,
            Streams::{DataWriter, InMemoryRandomAccessStream},
        },
        Win32::{
            Foundation::{E_FAIL, ERROR_SUCCESS},
            System::{
                Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
                WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
            },
        },
        core::{Error, HSTRING, PCWSTR, Result, w},
    };

    static PLAYER: Mutex<Option<MediaPlayer>> = Mutex::new(None);

    struct Runtime;

    impl Runtime {
        fn initialize() -> Result<Self> {
            // Playback is called on a blocking worker, outside the WebView apartment.
            unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
            Ok(Self)
        }
    }

    impl Drop for Runtime {
        fn drop(&mut self) {
            // Each successful initialization must be balanced on its calling thread.
            unsafe { RoUninitialize() };
        }
    }

    pub(super) fn play(options: DownloadSoundOptions) -> Result<()> {
        let _runtime = Runtime::initialize()?;
        let mut current = PLAYER
            .lock()
            .map_err(|_| Error::new(E_FAIL, "알림음 재생 상태를 확인하지 못했습니다."))?;
        if options.volume == 0 {
            if let Some(player) = current.as_ref() {
                player.Pause()?;
            }
            return Ok(());
        }

        let source = match options.sound {
            DownloadSound::System => system_sound()?,
            DownloadSound::Bell => built_in_sound(&[(880.0, 420)])?,
            DownloadSound::Chime => built_in_sound(&[(520.0, 160), (780.0, 260)])?,
        };
        let player = if let Some(player) = current.as_ref() {
            player
        } else {
            let player = MediaPlayer::new()?;
            player.CommandManager()?.SetIsEnabled(false)?;
            current.insert(player)
        };
        player.SetVolume(f64::from(options.volume) / 100.0)?;
        player.SetSource(&source)?;
        player.Play()
    }

    fn system_sound() -> Result<MediaSource> {
        let mut path = vec![0_u16; 32_768];
        let mut bytes = (path.len() * size_of::<u16>()) as u32;
        // Read the file assigned to the same Windows sound event as the earlier app.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"AppEvents\Schemes\Apps\.Default\SystemAsterisk\.Current"),
                PCWSTR::null(),
                RRF_RT_REG_SZ,
                None,
                Some(path.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if status != ERROR_SUCCESS || path[0] == 0 {
            return Err(Error::new(
                E_FAIL,
                "Windows 기본 알림음 설정을 확인해주세요.",
            ));
        }
        let end = path
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(path.len());
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from_wide(&path[..end]))?.join()?;
        MediaSource::CreateFromStorageFile(&file)
    }

    fn built_in_sound(notes: &[(f64, u32)]) -> Result<MediaSource> {
        const SAMPLE_RATE: u32 = 24_000;
        let data_bytes: u32 = notes
            .iter()
            .map(|(_, millis)| SAMPLE_RATE * millis / 1000 * 2)
            .sum();
        let mut wave = Vec::with_capacity(44 + data_bytes as usize);
        wave.extend_from_slice(b"RIFF");
        wave.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wave.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wave.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
        wave.extend_from_slice(&(2 * SAMPLE_RATE).to_le_bytes());
        wave.extend_from_slice(b"\x02\0\x10\0data");
        wave.extend_from_slice(&data_bytes.to_le_bytes());
        for &(frequency, millis) in notes {
            let count = SAMPLE_RATE * millis / 1000;
            for index in 0..count {
                let time = f64::from(index) / f64::from(SAMPLE_RATE);
                let remaining = f64::from(count - index - 1) / f64::from(SAMPLE_RATE);
                let envelope =
                    (time * 140.0).min(1.0) * (-time * 8.0).exp() * (remaining * 65.0).min(1.0);
                let phase = TAU * time * frequency;
                let sample =
                    (7500.0 * envelope * (phase.sin() + 0.16 * (2.01 * phase).sin())) as i16;
                wave.extend_from_slice(&sample.to_le_bytes());
            }
        }

        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream)?;
        writer.WriteBytes(&wave)?;
        writer.StoreAsync()?.join()?;
        writer.DetachStream()?;
        stream.Seek(0)?;
        MediaSource::CreateFromStream(&stream, &HSTRING::from("audio/wav"))
    }
}
