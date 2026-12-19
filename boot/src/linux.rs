//! Starts a Linux kernel through its built-in EFI stub.
use alloc::{vec, vec::Vec};
use uefi::boot::{self, LoadImageSource};
use uefi::proto::device_path::build::{self, DevicePathBuilder};
use uefi::proto::device_path::DevicePath;
use uefi::proto::loaded_image::LoadedImage;
use uefi::proto::BootPolicy;
use uefi::{CString16, Status};

pub fn boot_linux(cmdline: &str, extra: &str) -> uefi::Result {
    let device = boot::open_protocol_exclusive::<LoadedImage>(boot::image_handle())?
        .device()
        .ok_or(Status::NOT_FOUND)?;

    let mut storage = Vec::new();
    let path = {
        let dp = boot::open_protocol_exclusive::<DevicePath>(device)?;
        let mut builder = DevicePathBuilder::with_vec(&mut storage);
        for node in dp.node_iter() {
            builder = builder.push(&node).map_err(|_| Status::LOAD_ERROR)?;
        }
        let name = CString16::try_from("\\oskit\\vmlinuz").map_err(|_| Status::LOAD_ERROR)?;
        builder
            .push(&build::media::FilePath { path_name: &name })
            .and_then(DevicePathBuilder::finalize)
            .map_err(|_| Status::LOAD_ERROR)?
    };

    let kernel = boot::load_image(
        boot::image_handle(),
        LoadImageSource::FromDevicePath { device_path: path, boot_policy: BootPolicy::ExactMatch },
    )?;

    // The kernel reads its command line as UTF-16; it must outlive `start_image`.
    let mut options = vec![0u16; 0];
    options.extend(cmdline.encode_utf16());
    if !extra.trim().is_empty() {
        options.push(u16::from(b' '));
        options.extend(extra.trim().encode_utf16());
    }
    options.push(0);
    {
        let mut image = boot::open_protocol_exclusive::<LoadedImage>(kernel)?;
        // SAFETY: `options` lives until the kernel has taken over.
        unsafe { image.set_load_options(options.as_ptr().cast(), (options.len() * 2) as u32) };
    }
    boot::start_image(kernel)
}

/// Starts the person's own UEFI program (any language). `extra` is the chosen boot
/// menu entry, passed to the program as its load options (UTF-16 text).
pub fn start_custom(image: &[u8], extra: &str) -> uefi::Result {
    let child = boot::load_image(boot::image_handle(), LoadImageSource::FromBuffer { buffer: image, file_path: None })?;
    let mut options: Vec<u16> = extra.trim().encode_utf16().collect();
    options.push(0);
    {
        let mut li = boot::open_protocol_exclusive::<LoadedImage>(child)?;
        // SAFETY: `options` outlives the program, which runs inside `start_image` below.
        unsafe { li.set_load_options(options.as_ptr().cast(), (options.len() * 2) as u32) };
    }
    boot::start_image(child)
}
