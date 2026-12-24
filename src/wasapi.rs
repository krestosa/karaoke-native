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
