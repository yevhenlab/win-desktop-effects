use std::{cell::RefCell, ffi::c_void, mem::size_of, rc::Rc, slice};

use windows::{
    Win32::{
        Foundation::{DXGI_STATUS_OCCLUDED, E_FAIL, HMODULE, HWND, RPC_E_CHANGED_MODE},
        Graphics::{
            Direct3D::{
                D3D_DRIVER_TYPE_HARDWARE, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
                Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile},
                ID3DBlob,
            },
            Direct3D11::*,
            DirectComposition::{
                DCompositionCreateDevice, IDCompositionDevice, IDCompositionEffectGroup,
                IDCompositionTarget,
            },
            Dxgi::{Common::*, *},
            Imaging::*,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::{HiDpi::GetDpiForWindow, Shell::SHCreateMemStream},
    },
    core::{Error, GUID, HRESULT, Interface, PCSTR, Result, s},
};

use crate::aurora::{AuroraFrame, CURTAIN_COUNT, CURTAIN_VERTICES};
use crate::jellyfish::{JELLYFISH_VERTICES, JellyFrame, JellyScene};

use crate::effects::{Effect, EffectKind};
use crate::parameters::{self, Values};
use crate::profiling::{PassSample, Profiler};
use crate::settings::{EffectOptions, WidgetOptions};
use crate::widgets::{Widget, local_time};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Presentation {
    Accepted,
    Occluded,
    Other(HRESULT),
}

impl Presentation {
    pub fn description(self) -> String {
        match self {
            Self::Accepted => "DXGI accepted the frame.".into(),
            Self::Occluded => "DXGI reports that the wallpaper surface is occluded.".into(),
            Self::Other(status) => format!(
                "DXGI returned presentation status 0x{:08X}.",
                status.0 as u32
            ),
        }
    }
}

#[repr(C)]
struct Frame {
    resolution: [f32; 2],
    time: f32,
    reserved: u32,
    color: [f32; 4],
    parameters: Values,
}

#[repr(C)]
struct WidgetFrame {
    size: [f32; 2],
    reserved: [u32; 2],
    clock: [u32; 4],
    parameters: Values,
}

pub struct Renderer {
    device: Rc<RenderDevice>,
    _composition_target: IDCompositionTarget,
    opacity: IDCompositionEffectGroup,
    swap_chain: IDXGISwapChain1,
    target: [Option<ID3D11RenderTargetView>; 1],
    viewport: [D3D11_VIEWPORT; 1],
    frame: Frame,
    dpi_scale: f32,
    jelly_scene: Option<Box<JellyScene>>,
    layer: Option<ColorLayer>,
    layout: Option<Vec<PlacedWidget>>,
    options: EffectOptions,
    parameters: Option<Values>,
}

#[derive(Clone)]
pub struct PlacedWidget {
    pub widget: Widget,
    pub options: WidgetOptions,
    pub parameters: Values,
}

struct ColorLayer {
    target: [Option<ID3D11RenderTargetView>; 1],
    source: ID3D11ShaderResourceView,
}

pub struct RenderDevice {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    factory: IDXGIFactory2,
    composition: IDCompositionDevice,
    constants: ID3D11Buffer,
    widget_constants: ID3D11Buffer,
    active: RefCell<Vec<(Effect, EffectPipeline)>>,
    widgets: RefCell<Vec<(Widget, MeshPipeline)>>,
    color_program: RefCell<Option<ShaderProgram>>,
    profiler: RefCell<Profiler>,
}

struct ShaderProgram {
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
}

impl ShaderProgram {
    fn new(
        device: &ID3D11Device,
        shader: &[u8],
        filename: PCSTR,
        vertex_entry: PCSTR,
        pixel_entry: PCSTR,
    ) -> Result<Self> {
        let vertex_code = compile(shader, filename, vertex_entry, s!("vs_5_0"))?;
        let pixel_code = compile(shader, filename, pixel_entry, s!("ps_5_0"))?;
        let mut vertex = None;
        let mut pixel = None;
        unsafe {
            device.CreateVertexShader(blob_bytes(&vertex_code), None, Some(&mut vertex))?;
            device.CreatePixelShader(blob_bytes(&pixel_code), None, Some(&mut pixel))?;
        }
        Ok(Self {
            vertex: output(vertex)?,
            pixel: output(pixel)?,
        })
    }

    fn bind(&self, context: &ID3D11DeviceContext) {
        unsafe {
            context.VSSetShader(&self.vertex, None);
            context.PSSetShader(&self.pixel, None);
        }
    }
}

struct MeshPipeline {
    program: ShaderProgram,
    blend: ID3D11BlendState,
    rasterizer: ID3D11RasterizerState,
}

impl MeshPipeline {
    fn new(device: &ID3D11Device, program: ShaderProgram, additive: bool) -> Result<Self> {
        let destination = if additive {
            D3D11_BLEND_ONE
        } else {
            D3D11_BLEND_INV_SRC_ALPHA
        };
        let mut blend = None;
        let mut rasterizer = None;
        let mut desc = D3D11_BLEND_DESC::default();
        desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: destination,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: destination,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        unsafe {
            device.CreateBlendState(&desc, Some(&mut blend))?;
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut rasterizer),
            )?;
        }
        Ok(Self {
            program,
            blend: output(blend)?,
            rasterizer: output(rasterizer)?,
        })
    }

    fn draw(&self, context: &ID3D11DeviceContext, vertices: u32, instances: u32) {
        self.program.bind(context);
        unsafe {
            context.RSSetState(&self.rasterizer);
            context.OMSetBlendState(&self.blend, None, u32::MAX);
            context.DrawInstanced(vertices, instances, 0, 0);
            context.OMSetBlendState(None, None, u32::MAX);
            context.RSSetState(None);
        }
    }
}

struct FirePipeline {
    program: ShaderProgram,
    sparks: MeshPipeline,
    sampler: ID3D11SamplerState,
    log_bed: ID3D11ShaderResourceView,
    flames: ID3D11ShaderResourceView,
}

impl FirePipeline {
    fn new(device: &ID3D11Device, effect: &Effect) -> Result<Self> {
        let shader = effect.read("effect.hlsl")?;
        let program = ShaderProgram::new(
            device,
            &shader,
            s!("effect.hlsl"),
            s!("fire_vertex"),
            s!("fire_pixel"),
        )?;
        let spark_program = ShaderProgram::new(
            device,
            &shader,
            s!("effect.hlsl"),
            s!("spark_vertex"),
            s!("spark_pixel"),
        )?;
        let (log_bed, flames) = load_fire_textures(device, effect)?;
        Ok(Self {
            program,
            sparks: MeshPipeline::new(device, spark_program, false)?,
            sampler: texture_sampler(device)?,
            log_bed,
            flames,
        })
    }

    fn draw(&self, device: &RenderDevice) {
        self.program.bind(&device.context);
        unsafe {
            device.context.PSSetShaderResources(
                0,
                Some(&[Some(self.log_bed.clone()), Some(self.flames.clone())]),
            );
            device
                .context
                .PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            device.context.Draw(3, 0);
            device.context.PSSetShaderResources(0, Some(&[None, None]));
        }
        self.sparks.draw(&device.context, 6, 26);
    }
}

fn texture_sampler(device: &ID3D11Device) -> Result<ID3D11SamplerState> {
    let mut sampler = None;
    unsafe {
        device.CreateSamplerState(
            &D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            },
            Some(&mut sampler),
        )?;
    }
    output(sampler)
}

fn with_imaging_factory<T>(read: impl FnOnce(&IWICImagingFactory) -> Result<T>) -> Result<T> {
    struct Apartment(bool);
    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    unsafe {
        let apartment = CoInitializeEx(None, COINIT_MULTITHREADED);
        if apartment != RPC_E_CHANGED_MODE {
            apartment.ok()?;
        }
        let _apartment = Apartment(apartment.is_ok());
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        read(&factory)
    }
}

fn load_fire_textures(
    device: &ID3D11Device,
    effect: &Effect,
) -> Result<(ID3D11ShaderResourceView, ID3D11ShaderResourceView)> {
    with_imaging_factory(|factory| {
        let (width, height, mut pixels) = decode_png(
            factory,
            &effect.read("slow-fire.png")?,
            &GUID_WICPixelFormat32bppRGBA,
            4,
        )?;
        let (mask_width, mask_height, mask) = decode_png(
            factory,
            &effect.read("slow-fire-log-mask.png")?,
            &GUID_WICPixelFormat8bppGray,
            1,
        )?;
        if (width, height) != (mask_width, mask_height) {
            return Err(Error::new(
                E_FAIL,
                "The log mask does not match the fire artwork.",
            ));
        }
        let (rgba, _) = pixels.as_chunks_mut::<4>();
        for (pixel, coverage) in rgba.iter_mut().zip(mask) {
            pixel[3] = coverage;
        }
        let log_bed = upload_rgba(device, width, height, &pixels)?;
        let (width, height, pixels) = decode_png(
            factory,
            &effect.read("slow-fire-flames.png")?,
            &GUID_WICPixelFormat32bppRGBA,
            4,
        )?;
        let flames = upload_rgba(device, width, height, &pixels)?;
        Ok((log_bed, flames))
    })
}

fn upload_rgba(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<ID3D11ShaderResourceView> {
    let mut texture = None;
    unsafe {
        device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            },
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: pixels.as_ptr().cast(),
                SysMemPitch: width * 4,
                SysMemSlicePitch: 0,
            }),
            Some(&mut texture),
        )?;
        let mut view = None;
        device.CreateShaderResourceView(&output(texture)?, None, Some(&mut view))?;
        output(view)
    }
}

fn decode_png(
    factory: &IWICImagingFactory,
    png: &[u8],
    format: &GUID,
    bytes_per_pixel: u32,
) -> Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let stream = SHCreateMemStream(Some(png))
            .ok_or_else(|| Error::new(E_FAIL, "Could not open the embedded artwork."))?;
        let frame = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)?
            .GetFrame(0)?;
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            format,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let (mut width, mut height) = (0, 0);
        converter.GetSize(&mut width, &mut height)?;
        let stride = width * bytes_per_pixel;
        let mut pixels = vec![0; stride as usize * height as usize];
        converter.CopyPixels(std::ptr::null(), stride, &mut pixels)?;
        Ok((width, height, pixels))
    }
}

struct GeometryPipeline<T> {
    mesh: MeshPipeline,
    geometry: ID3D11Buffer,
    frame_type: std::marker::PhantomData<T>,
}

impl<T> GeometryPipeline<T> {
    fn new(device: &ID3D11Device, program: ShaderProgram, additive: bool) -> Result<Self> {
        let mut geometry = None;
        unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<T>() as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut geometry),
            )?;
        }
        Ok(Self {
            mesh: MeshPipeline::new(device, program, additive)?,
            geometry: output(geometry)?,
            frame_type: std::marker::PhantomData,
        })
    }

    fn draw(&self, context: &ID3D11DeviceContext, frame: &T, vertices: u32, instances: u32) {
        unsafe {
            context.UpdateSubresource(
                &self.geometry,
                0,
                None,
                std::ptr::from_ref(frame).cast(),
                0,
                0,
            );
            context.VSSetConstantBuffers(1, Some(&[Some(self.geometry.clone())]));
        }
        self.mesh.draw(context, vertices, instances);
    }
}

impl RenderDevice {
    pub fn new() -> Result<Rc<Self>> {
        unsafe {
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device: ID3D11Device = output(device)?;
            let context = output(context)?;
            let dxgi_device = device.cast::<IDXGIDevice>()?;
            let adapter = dxgi_device.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
            let mut constants = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Frame>() as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;
            let constants = output(constants)?;
            let mut widget_constants = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<WidgetFrame>() as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut widget_constants),
            )?;
            let widget_constants = output(widget_constants)?;
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetConstantBuffers(0, Some(&[Some(constants.clone())]));
            context.PSSetConstantBuffers(0, Some(&[Some(constants.clone())]));
            context.VSSetConstantBuffers(2, Some(&[Some(widget_constants.clone())]));
            context.PSSetConstantBuffers(2, Some(&[Some(widget_constants.clone())]));
            Ok(Rc::new(Self {
                device,
                context,
                factory,
                composition,
                constants,
                widget_constants,
                active: RefCell::new(Vec::new()),
                widgets: RefCell::new(Vec::new()),
                color_program: RefCell::new(None),
                profiler: RefCell::new(Profiler::default()),
            }))
        }
    }

    pub fn begin_profile(&self) -> Option<Vec<PassSample>> {
        self.profiler
            .borrow_mut()
            .begin_frame(&self.device, &self.context)
    }

    pub fn end_profile(&self) {
        self.profiler.borrow_mut().end_frame(&self.context);
    }

    pub fn prepare(&self, effect: &Effect) -> Result<()> {
        let mut active = self.active.borrow_mut();
        if active.iter().any(|(loaded, _)| loaded == effect) {
            return Ok(());
        }
        let pipeline = EffectPipeline::load(&self.device, effect).map_err(|error| {
            Error::new(
                error.code(),
                format!("{}: {error}", effect.folder.display()),
            )
        })?;
        active.push((effect.clone(), pipeline));
        Ok(())
    }

    pub fn keep_effects(&self, mut keep: impl FnMut(&Effect) -> bool) {
        self.active.borrow_mut().retain(|(effect, _)| keep(effect));
    }

    pub fn load_widgets(&self, widgets: Vec<Widget>) -> Vec<String> {
        let mut active = self.widgets.borrow_mut();
        let mut previous = std::mem::take(&mut *active);
        let mut messages = Vec::new();
        for widget in widgets {
            let path = widget.folder.join("widget.hlsl");
            let loaded = std::fs::read(&path)
                .map_err(|error| Error::new(E_FAIL, error.to_string()))
                .and_then(|source| {
                    let program = ShaderProgram::new(
                        &self.device,
                        &source,
                        s!("widget.hlsl"),
                        s!("widget_vertex"),
                        s!("widget_pixel"),
                    )?;
                    MeshPipeline::new(&self.device, program, false)
                });
            match loaded {
                Ok(pipeline) => active.push((widget, pipeline)),
                Err(error) => {
                    messages.push(format!(
                        "Could not load widget {} from {}: {error}",
                        widget.name,
                        path.display()
                    ));
                    if let Some(index) = previous
                        .iter()
                        .position(|(old, _)| old.folder == widget.folder)
                    {
                        active.push(previous.swap_remove(index));
                    }
                }
            }
        }
        messages
    }

    fn draw_widgets(
        &self,
        resolution: [f32; 2],
        dpi_scale: f32,
        clock: [u32; 4],
        layout: Option<&[PlacedWidget]>,
        display: Option<&str>,
        profiler: &mut Profiler,
    ) {
        for (widget, pipeline) in self.widgets.borrow().iter() {
            let (bounds, parameters) = if let Some(layout) = layout {
                let Some(placed) = layout
                    .iter()
                    .find(|placed| placed.widget.folder == widget.folder && placed.options.enabled)
                else {
                    continue;
                };
                (
                    placed
                        .options
                        .fitted(resolution.map(|value| value as u32))
                        .map(|value| value as f32),
                    placed.parameters,
                )
            } else {
                if !widget.enabled_by_default {
                    continue;
                }
                (
                    widget.bounds(resolution, dpi_scale),
                    parameters::resolve(&widget.parameters, None),
                )
            };
            let [x, y, w, h] = bounds;
            let timing = display.and_then(|display| {
                profiler
                    .begin_pass(&self.device, &self.context)
                    .map(|marker| (display, marker))
            });
            let viewport = D3D11_VIEWPORT {
                TopLeftX: x,
                TopLeftY: y,
                Width: w,
                Height: h,
                MaxDepth: 1.0,
                ..Default::default()
            };
            let constants = WidgetFrame {
                size: [w, h],
                reserved: [0; 2],
                clock,
                parameters,
            };
            unsafe {
                self.context.RSSetViewports(Some(&[viewport]));
                self.context.UpdateSubresource(
                    &self.widget_constants,
                    0,
                    None,
                    (&raw const constants).cast(),
                    0,
                    0,
                );
            }
            pipeline.draw(&self.context, 3, 1);
            if let Some((display, marker)) = timing {
                profiler.end_pass(&self.context, marker, display, &widget.folder);
            }
        }
    }
}

enum EffectPipeline {
    Shader(ShaderProgram),
    Image(ShaderProgram, ID3D11ShaderResourceView, ID3D11SamplerState),
    Aurora(ShaderProgram, GeometryPipeline<AuroraFrame>),
    Jellyfish(ShaderProgram, GeometryPipeline<JellyFrame>),
    Fire(FirePipeline),
}

impl EffectPipeline {
    fn load(device: &ID3D11Device, effect: &Effect) -> Result<Self> {
        if effect.kind == EffectKind::Fire {
            return Ok(Self::Fire(FirePipeline::new(device, effect)?));
        }
        let program = ShaderProgram::new(
            device,
            &effect.read("effect.hlsl")?,
            s!("effect.hlsl"),
            s!("vertex_main"),
            s!("pixel_main"),
        )?;
        match effect.kind {
            EffectKind::Shader => Ok(Self::Shader(program)),
            EffectKind::Image => {
                let texture = with_imaging_factory(|factory| {
                    let (width, height, pixels) = decode_png(
                        factory,
                        &effect.read("image.png")?,
                        &GUID_WICPixelFormat32bppRGBA,
                        4,
                    )?;
                    upload_rgba(device, width, height, &pixels)
                })?;
                Ok(Self::Image(program, texture, texture_sampler(device)?))
            }
            EffectKind::Aurora => {
                let geometry = ShaderProgram::new(
                    device,
                    &effect.read("geometry.hlsl")?,
                    s!("geometry.hlsl"),
                    s!("aurora_vertex"),
                    s!("aurora_pixel"),
                )?;
                Ok(Self::Aurora(
                    program,
                    GeometryPipeline::new(device, geometry, true)?,
                ))
            }
            EffectKind::Jellyfish => {
                let geometry = ShaderProgram::new(
                    device,
                    &effect.read("geometry.hlsl")?,
                    s!("geometry.hlsl"),
                    s!("jelly_vertex"),
                    s!("jelly_pixel"),
                )?;
                Ok(Self::Jellyfish(
                    program,
                    GeometryPipeline::new(device, geometry, false)?,
                ))
            }
            EffectKind::Fire => unreachable!(),
        }
    }

    fn draw(
        &self,
        device: &RenderDevice,
        time: f32,
        resolution: [f32; 2],
        jelly_scene: &mut Option<Box<JellyScene>>,
    ) {
        let context = &device.context;
        if let Self::Fire(fire) = self {
            fire.draw(device);
            return;
        }
        let program = match self {
            Self::Shader(program)
            | Self::Image(program, ..)
            | Self::Aurora(program, _)
            | Self::Jellyfish(program, _) => program,
            Self::Fire(_) => unreachable!(),
        };
        program.bind(context);
        unsafe {
            if let Self::Image(_, view, sampler) = self {
                context.PSSetShaderResources(0, Some(&[Some(view.clone())]));
                context.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
            }
            context.Draw(3, 0);
            if matches!(self, Self::Image(..)) {
                context.PSSetShaderResources(0, Some(&[None]));
            }
        }
        match self {
            Self::Aurora(_, mesh) => mesh.draw(
                context,
                &AuroraFrame::at(time),
                CURTAIN_VERTICES,
                CURTAIN_COUNT as u32,
            ),
            Self::Jellyfish(_, mesh) => {
                let scene = jelly_scene.get_or_insert_with(|| {
                    Box::new(JellyScene::new(time, resolution[0] / resolution[1]))
                });
                mesh.draw(context, &scene.frame_at(time), JELLYFISH_VERTICES, 1);
            }
            _ => {}
        }
    }
}

impl Renderer {
    #[cfg(test)]
    pub fn sample_frame(&mut self, time: f32, effect: &Effect) -> Result<Vec<[u8; 4]>> {
        self.sample_frame_at(time, effect, [12, 34, 56, 0], None)
    }

    #[cfg(test)]
    pub fn sample_frame_at(
        &mut self,
        time: f32,
        effect: &Effect,
        clock: [u32; 4],
        region: Option<[usize; 4]>,
    ) -> Result<Vec<[u8; 4]>> {
        // Fill both flip-model buffers with the same frame before reading one back.
        self.draw_at(time, effect, clock, None)?;
        self.draw_at(time, effect, clock, None)?;
        unsafe {
            let source: ID3D11Texture2D = self.swap_chain.GetBuffer(0)?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            source.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;
            let mut staging = None;
            self.device
                .device
                .CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging = output(staging)?;
            self.device.context.CopyResource(&staging, &source);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.device
                .context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let (columns, rows): (Vec<_>, Vec<_>) = if let Some([x, y, w, h]) = region {
                ((x..x + w).collect(), (y..y + h).collect())
            } else {
                (
                    (1..32)
                        .map(|column| column * desc.Width as usize / 32)
                        .collect(),
                    (1..32).map(|row| row * desc.Height as usize / 32).collect(),
                )
            };
            let mut pixels = Vec::with_capacity(columns.len() * rows.len());
            for y in rows {
                let scanline = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                for &x in &columns {
                    pixels.push(scanline.add(x * 4).cast::<[u8; 4]>().read());
                }
            }
            self.device.context.Unmap(&staging, 0);
            Ok(pixels)
        }
    }

    pub fn for_display(
        device: Rc<RenderDevice>,
        window: HWND,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        unsafe {
            let swap_chain = device.factory.CreateSwapChainForComposition(
                &device.device,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: width,
                    Height: height,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                    ..Default::default()
                },
                None,
            )?;
            // Bind the GPU buffers to a compositor visual owned by our child window.
            let composition_target = device.composition.CreateTargetForHwnd(window, true)?;
            let visual = device.composition.CreateVisual()?;
            let opacity = device.composition.CreateEffectGroup()?;
            visual.SetContent(&swap_chain)?;
            visual.SetEffect(&opacity)?;
            composition_target.SetRoot(&visual)?;
            device.composition.Commit()?;

            let back_buffer: ID3D11Texture2D = swap_chain.GetBuffer(0)?;
            let mut target = None;
            device
                .device
                .CreateRenderTargetView(&back_buffer, None, Some(&mut target))?;

            Ok(Self {
                device,
                _composition_target: composition_target,
                opacity,
                swap_chain,
                target: [Some(output(target)?)],
                viewport: [D3D11_VIEWPORT {
                    Width: width as f32,
                    Height: height as f32,
                    MaxDepth: 1.0,
                    ..Default::default()
                }],
                frame: Frame {
                    resolution: [width as f32, height as f32],
                    time: 0.0,
                    reserved: 0,
                    color: [1.0, 1.0, 0.0, 0.0],
                    parameters: [0; parameters::SLOTS],
                },
                dpi_scale: GetDpiForWindow(window).max(96) as f32 / 96.0,
                jelly_scene: None,
                layer: None,
                layout: None,
                options: EffectOptions::default(),
                parameters: None,
            })
        }
    }

    pub fn set_wallpaper_hidden(&self, hidden: bool) -> Result<()> {
        unsafe {
            self.opacity.SetOpacity2(if hidden { 1.0 } else { 0.61 })?;
            self.device.composition.Commit()
        }
    }

    #[cfg(test)]
    pub fn draw(&mut self, time: f32, effect: &Effect) -> Result<Presentation> {
        self.draw_on_screen(time, effect, None)
    }

    pub fn draw_on_screen(
        &mut self,
        time: f32,
        effect: &Effect,
        display: Option<&str>,
    ) -> Result<Presentation> {
        self.draw_at(
            time,
            effect,
            if self.has_widgets() {
                local_time()
            } else {
                [0; 4]
            },
            display,
        )
    }

    pub fn has_widgets(&self) -> bool {
        self.layout.as_ref().map_or_else(
            || !self.device.widgets.borrow().is_empty(),
            |layout| layout.iter().any(|placed| placed.options.enabled),
        )
    }

    pub fn configure(
        &mut self,
        options: EffectOptions,
        parameters: Values,
        widgets: Vec<PlacedWidget>,
    ) -> Result<()> {
        let apply_color = options.brightness != 100 || options.saturation != 100;
        if apply_color && self.layer.is_none() {
            let mut program = self.device.color_program.borrow_mut();
            if program.is_none() {
                *program = Some(ShaderProgram::new(
                    &self.device.device,
                    include_bytes!("color_adjustment.hlsl"),
                    s!("color_adjustment.hlsl"),
                    s!("vertex_main"),
                    s!("pixel_main"),
                )?);
            }
            self.layer = Some(ColorLayer::new(&self.device.device, self.frame.resolution)?);
        } else if !apply_color {
            self.layer = None;
        }
        self.options = options;
        self.parameters = Some(parameters);
        self.layout = Some(widgets);
        Ok(())
    }

    fn draw_at(
        &mut self,
        time: f32,
        effect: &Effect,
        clock: [u32; 4],
        display: Option<&str>,
    ) -> Result<Presentation> {
        if effect.kind != EffectKind::Jellyfish {
            self.jelly_scene = None;
        }
        self.frame.time = time;
        self.frame.parameters = self
            .parameters
            .unwrap_or_else(|| parameters::resolve(&effect.parameters, None));
        self.frame.color = [
            self.options.brightness as f32 / 100.0,
            self.options.saturation as f32 / 100.0,
            0.0,
            0.0,
        ];
        self.device.prepare(effect)?;
        let mut profiler = self.device.profiler.borrow_mut();
        let timing = display.and_then(|display| {
            profiler
                .begin_pass(&self.device.device, &self.device.context)
                .map(|marker| (display, marker))
        });
        unsafe {
            // Flip-model presentation unbinds the back buffer after each frame.
            self.device.context.OMSetRenderTargets(
                Some(
                    self.layer
                        .as_ref()
                        .map_or(&self.target, |layer| &layer.target),
                ),
                None,
            );
            self.device.context.RSSetViewports(Some(&self.viewport));
            self.device.context.UpdateSubresource(
                &self.device.constants,
                0,
                None,
                (&raw const self.frame).cast::<c_void>(),
                0,
                0,
            );
            let active = self.device.active.borrow();
            let (_, pipeline) = active
                .iter()
                .find(|(loaded, _)| loaded == effect)
                .expect("effect is prepared");
            pipeline.draw(
                &self.device,
                time,
                self.frame.resolution,
                &mut self.jelly_scene,
            );
            if let Some(layer) = &self.layer {
                let context = &self.device.context;
                context.OMSetRenderTargets(Some(&self.target), None);
                self.device
                    .color_program
                    .borrow()
                    .as_ref()
                    .expect("color shader is ready")
                    .bind(context);
                context.PSSetShaderResources(0, Some(&[Some(layer.source.clone())]));
                context.Draw(3, 0);
                context.PSSetShaderResources(0, Some(&[None]));
            }
            if let Some((display, marker)) = timing {
                profiler.end_pass(&self.device.context, marker, display, &effect.folder);
            }
            // Composite into the same desktop surface after the effect and before presentation.
            self.device.draw_widgets(
                self.frame.resolution,
                self.dpi_scale,
                clock,
                self.layout.as_deref(),
                display,
                &mut profiler,
            );
            let status = self.swap_chain.Present(0, DXGI_PRESENT(0));
            status.ok()?;
            Ok(match status {
                HRESULT(0) => Presentation::Accepted,
                DXGI_STATUS_OCCLUDED => Presentation::Occluded,
                other => Presentation::Other(other),
            })
        }
    }
}

impl ColorLayer {
    fn new(device: &ID3D11Device, [width, height]: [f32; 2]) -> Result<Self> {
        unsafe {
            let mut texture = None;
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: width as u32,
                    Height: height as u32,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )?;
            let texture = output(texture)?;
            let (mut target, mut source) = (None, None);
            device.CreateRenderTargetView(&texture, None, Some(&mut target))?;
            device.CreateShaderResourceView(&texture, None, Some(&mut source))?;
            Ok(Self {
                target: [Some(output(target)?)],
                source: output(source)?,
            })
        }
    }
}

fn compile(shader: &[u8], filename: PCSTR, entry: PCSTR, profile: PCSTR) -> Result<ID3DBlob> {
    let mut bytecode = None;
    let mut diagnostics = None;
    let result = unsafe {
        D3DCompile(
            shader.as_ptr().cast(),
            shader.len(),
            filename,
            None,
            None,
            entry,
            profile,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut bytecode,
            Some(&mut diagnostics),
        )
    };
    if let Err(error) = result {
        if let Some(diagnostics) = diagnostics {
            let message = String::from_utf8_lossy(unsafe { blob_bytes(&diagnostics) });
            return Err(Error::new(error.code(), message.trim_end_matches('\0')));
        }
        return Err(error);
    }
    output(bytecode)
}

unsafe fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe { slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

fn output<T>(value: Option<T>) -> Result<T> {
    value.ok_or_else(|| Error::new(E_FAIL, "Direct3D returned an empty resource."))
}
