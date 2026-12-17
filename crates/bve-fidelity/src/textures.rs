//! Texture helpers.

/// The size of the first mip.
pub(crate) fn texture_size(texture: &wgpu::Texture) -> [u32; 2] {
    [texture.width(), texture.height()]
}

/// A texture compute shaders write and everything else reads.
pub(crate) fn storage_texture(
    device: &wgpu::Device,
    label: &str,
    [width, height]: [u32; 2],
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    let mut usage = wgpu::TextureUsages::STORAGE_BINDING
        | wgpu::TextureUsages::TEXTURE_BINDING
        | wgpu::TextureUsages::COPY_SRC
        | wgpu::TextureUsages::COPY_DST;
    if format == wgpu::TextureFormat::R32Uint {
        usage |= wgpu::TextureUsages::STORAGE_ATOMIC;
    }
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}
