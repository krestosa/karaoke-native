use windows::Win32::{
    Media::Audio::{
        eCapture, eConsole, eRender, IAudioClient3, IMMDeviceEnumerator, MMDeviceEnumerator,
    },
    System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    },
};
pub fn probe() -> Result<(), String> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let result = (|| -> windows::core::Result<()> {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            for (flow, label) in [(eRender, "output"), (eCapture, "input")] {
                let d = e.GetDefaultAudioEndpoint(flow, eConsole)?;
                let client: IAudioClient3 = d.Activate(CLSCTX_ALL, None)?;
                let (mut default_device, mut minimum_device) = (0i64, 0i64);
                client.GetDevicePeriod(Some(&mut default_device), Some(&mut minimum_device))?;
                println!(
                    "{label} exclusive_min_period_ms={:.4} shared_default_device_ms={:.4}",
                    minimum_device as f64 / 10000.,
                    default_device as f64 / 10000.
                );
                let fmt = client.GetMixFormat()?;
                let rate = (*fmt).nSamplesPerSec;
                let channels = (*fmt).nChannels;
                let (mut default, mut fundamental, mut min, mut max) = (0, 0, 0, 0);
                let periods = client.GetSharedModeEnginePeriod(
                    fmt,
                    &mut default,
                    &mut fundamental,
                    &mut min,
                    &mut max,
                );
                CoTaskMemFree(Some(fmt.cast()));
                periods?;
                println!("{label} rate={rate} channels={channels} min_frames={min} default_frames={default} fundamental_frames={fundamental} max_frames={max} min_ms={:.3} default_ms={:.3}",min as f64*1000./rate as f64,default as f64*1000./rate as f64);
            }
            Ok(())
        })();
        CoUninitialize();
        result.map_err(|e| e.to_string())
    }
}

// Read-only capability probe: initialize a temporary shared stream but never
// start it. Check raw and category-specific periods instead of assuming the
// default mode describes every driver mode.
pub fn probe_modes() -> Result<(), String> {
    use windows::{
        core::{BSTR, GUID},
        Win32::{
            Foundation::BOOL, Media::Audio::*, System::Com::STGM_READ,
            UI::Shell::PropertiesSystem::PROPERTYKEY,
        },
    };
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let result = (|| -> windows::core::Result<()> {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let key = PROPERTYKEY {
                fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
                pid: 14,
            };
            for (flow, label) in [(eCapture, "input"), (eRender, "output")] {
                let devices = e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
                for i in 0..devices.GetCount()? {
                    let d = devices.Item(i)?;
                    let name = d
                        .OpenPropertyStore(STGM_READ)
                        .and_then(|s| s.GetValue(&key))
                        .and_then(|v| BSTR::try_from(&v))
                        .map(|v| v.to_string())
                        .unwrap_or_else(|_| format!("endpoint {i}"));
                    println!("{label} {name}");
                    for (mode, cat, opts) in [
                        ("default", AudioCategory_Other, AUDCLNT_STREAMOPTIONS_NONE),
                        ("raw", AudioCategory_Other, AUDCLNT_STREAMOPTIONS_RAW),
                        ("media", AudioCategory_Media, AUDCLNT_STREAMOPTIONS_NONE),
                        ("media_raw", AudioCategory_Media, AUDCLNT_STREAMOPTIONS_RAW),
                        (
                            "game_effects",
                            AudioCategory_GameEffects,
                            AUDCLNT_STREAMOPTIONS_NONE,
                        ),
                        ("speech", AudioCategory_Speech, AUDCLNT_STREAMOPTIONS_NONE),
                    ] {
                        let c: IAudioClient3 = d.Activate(CLSCTX_ALL, None)?;
                        let props = AudioClientProperties {
                            cbSize: std::mem::size_of::<AudioClientProperties>() as u32,
                            bIsOffload: BOOL(0),
                            eCategory: cat,
                            Options: opts,
                        };
                        if let Err(e) = c.SetClientProperties(&props) {
                            println!("  {mode} properties_rejected={:#x}", e.code().0);
                            continue;
                        }
                        let fmt = c.GetMixFormat()?;
                        let rate = (*fmt).nSamplesPerSec;
                        let (mut default, mut fundamental, mut min, mut max) = (0, 0, 0, 0);
                        let periods = c.GetSharedModeEnginePeriod(
                            fmt,
                            &mut default,
                            &mut fundamental,
                            &mut min,
                            &mut max,
                        );
                        let requested = rate / 1000;
                        let attempt = c.InitializeSharedAudioStream(
                            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                            requested,
                            fmt,
                            None,
                        );
                        CoTaskMemFree(Some(fmt.cast()));
                        let result = match attempt {
                            Ok(()) => format!("accepted buffer_frames={}", c.GetBufferSize()?),
                            Err(e) => format!("rejected={:#x}", e.code().0),
                        };
                        match periods{Ok(())=>println!("  {mode} rate={rate} min_frames={min} min_ms={:.3} request_1ms={result}",min as f64*1000./rate as f64),Err(e)=>println!("  {mode} period_error={:#x} request_1ms={result}",e.code().0)}
                    }
                }
            }
            Ok(())
        })();
        CoUninitialize();
        result.map_err(|e| e.to_string())
    }
}
