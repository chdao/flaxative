//! The window's rounded outer corners (#1500): a window that draws its own title bar has
//! rounded corners in its normal floating state, as Discord's and KDE Breeze's windows do, and
//! the desktop shows through outside the curve.
//!
//! iced 0.14 clips only to rectangles (a layer's scissor), and a container's border radius
//! rounds its own background, not what its children draw at its corners. So the corners are
//! cut after everything else is drawn: [`rounded`] draws its content, then a corner mask in a
//! layer of its own, the last of the frame. The mask is a wgpu primitive
//! (`window_corners.wgsl` inline below) whose blend state multiplies what is already in the
//! frame by the curve's coverage (`dst × coverage`, colour and alpha): outside the curve the
//! pixels become `(0, 0, 0, 0)`, inside they stay as they are, and the one-pixel edge is
//! antialiased. With pre-multiplied alpha a drawn quad could never erase what is under it;
//! this one does, so whatever paints edge to edge (the title bar, a modal's dim backdrop, the
//! lightbox, the call view) is cut with the rest, and the window keeps its opaque background.
//!
//! iced's overlays (tooltips, the hover bar of a message) are drawn after the window's widget
//! tree; [`rounded`] wraps each of them (and theirs, nested) so the mask is drawn again after
//! each, the last thing of the frame either way.
//!
//! The pixels outside the curve are transparent only on a surface that keeps its alpha: the
//! window is opened transparent (`app::dressed`) where the desktop composites it, and iced's
//! compositor configures the surface with a pre- or post-multiplied alpha mode whenever the
//! surface offers one. iced's software renderer (no GPU) has no primitives: there the corners
//! stay square.

use std::fmt;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, overlay};
use iced::widget::shader::{self, Shader, Viewport};
use iced::{Event, Length, Rectangle, Size, Vector, mouse, wgpu};

use crate::Element;
use crate::theme::Theme;

/// The radius of the window's outer corners, in logical pixels at zoom 100 %: between KDE
/// Breeze's (8 px at 100 %) and Discord's (about 12 px). Window chrome: it follows the
/// monitor's scale, never the app zoom.
pub const CORNER_RADIUS: f32 = 10.0;

/// `content`, the whole window, with its four outer corners cut to a radius of `radius`
/// logical pixels (the frame's scale applies: [`CORNER_RADIUS`] divided by the app zoom keeps
/// the window's radius at the monitor's scale). It keeps `content`'s widget tree, so turning
/// the corners on and off (maximising) loses no widget state.
pub fn rounded<'a, M: 'a>(content: Element<'a, M>, radius: f32) -> Element<'a, M> {
    Element::new(Rounded { content, radius })
}

struct Rounded<'a, M> {
    content: Element<'a, M>,
    radius: f32,
}

impl<M> Widget<M, Theme, iced::Renderer> for Rounded<'_, M> {
    // The content's own tree, so that the corners keep its widgets' state.
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
        draw_mask(renderer, theme, style, layout.bounds(), self.radius);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        let window = layout.bounds();
        let radius = self.radius;
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
            .map(|inner| masked(inner, window, radius))
    }
}

/// `inner` with the corner mask drawn after it, over `window`.
fn masked<'a, M: 'a>(
    inner: overlay::Element<'a, M, Theme, iced::Renderer>,
    window: Rectangle,
    radius: f32,
) -> overlay::Element<'a, M, Theme, iced::Renderer> {
    overlay::Element::new(Box::new(Masked {
        inner,
        window,
        radius,
    }))
}

/// An overlay of the window, then the corner mask: iced draws overlays after the widget tree
/// (and an overlay's own overlays after it), so the mask is drawn again after each.
struct Masked<'a, M> {
    inner: overlay::Element<'a, M, Theme, iced::Renderer>,
    window: Rectangle,
    radius: f32,
}

impl<M> overlay::Overlay<M, Theme, iced::Renderer> for Masked<'_, M> {
    fn layout(&mut self, renderer: &iced::Renderer, bounds: Size) -> layout::Node {
        self.inner.as_overlay_mut().layout(renderer, bounds)
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.inner
            .as_overlay()
            .draw(renderer, theme, style, layout, cursor);
        draw_mask(renderer, theme, style, self.window, self.radius);
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.inner
            .as_overlay_mut()
            .operate(layout, renderer, operation);
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
    ) {
        self.inner
            .as_overlay_mut()
            .update(event, layout, cursor, renderer, clipboard, shell);
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.inner
            .as_overlay()
            .mouse_interaction(layout, cursor, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        let window = self.window;
        let radius = self.radius;
        self.inner
            .as_overlay_mut()
            .overlay(layout, renderer)
            .map(|nested| masked(nested, window, radius))
    }

    fn index(&self) -> f32 {
        self.inner.as_overlay().index()
    }
}

/// The corner mask over `window`, in a layer of its own after what is drawn so far. Only the
/// wgpu renderer draws primitives: on the software renderer nothing is drawn (square corners).
fn draw_mask(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    style: &renderer::Style,
    window: Rectangle,
    radius: f32,
) {
    if !matches!(renderer, iced::Renderer::Primary(_)) || radius.is_nan() || radius <= 0.0 {
        return;
    }
    // The shader widget is the one public way to hand iced_wgpu a primitive (as the video
    // widget does): drawn here, over the window.
    let shader: Shader<(), MaskProgram> = Shader::new(MaskProgram { radius })
        .width(Length::Fill)
        .height(Length::Fill);
    let shader_tree = Tree {
        tag: <Shader<(), MaskProgram> as Widget<(), Theme, iced::Renderer>>::tag(&shader),
        state: <Shader<(), MaskProgram> as Widget<(), Theme, iced::Renderer>>::state(&shader),
        children: Vec::new(),
    };
    let node = layout::Node::new(window.size()).move_to(window.position());
    renderer.with_layer(window, |renderer| {
        <Shader<(), MaskProgram> as Widget<(), Theme, iced::Renderer>>::draw(
            &shader,
            &shader_tree,
            renderer,
            theme,
            style,
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &window,
        );
    });
}

struct MaskProgram {
    radius: f32,
}

impl<M> shader::Program<M> for MaskProgram {
    type State = ();
    type Primitive = CornerMask;

    fn draw(&self, _state: &(), _cursor: mouse::Cursor, _bounds: Rectangle) -> CornerMask {
        CornerMask {
            radius: self.radius,
        }
    }
}

/// The mask of one frame: the corners' radius in logical pixels.
struct CornerMask {
    radius: f32,
}

impl fmt::Debug for CornerMask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CornerMask")
            .field("radius", &self.radius)
            .finish()
    }
}

/// The uniforms: the frame's physical size (2 × f32), the radius in physical pixels, padding.
const MASK_BYTES: u64 = 16;

/// The mask's pipeline and its one uniform buffer. A window draws its mask at most twice a
/// frame (after the tree and after an overlay), both with the same values; each window's frame
/// is prepared and submitted before the next one's.
struct MaskPipeline {
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// The frame's physical size, as last prepared.
    size: (u32, u32),
}

const SHADER: &str = r"
struct Mask {
    size: vec2<f32>,
    radius: f32,
    pad: f32,
};

@group(0) @binding(0) var<uniform> mask: Mask;

// Four squares of the radius' side, one in each corner of the frame: six vertices each.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    var quad = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let corner = index / 6u;
    let side = min(ceil(mask.radius) + 1.0, min(mask.size.x, mask.size.y) * 0.5);
    var origin = vec2<f32>(0.0, 0.0);
    if (corner == 1u || corner == 3u) {
        origin.x = mask.size.x - side;
    }
    if (corner >= 2u) {
        origin.y = mask.size.y - side;
    }
    let pixel = origin + quad[index % 6u] * side;
    return vec4<f32>(pixel.x / mask.size.x * 2.0 - 1.0, 1.0 - pixel.y / mask.size.y * 2.0, 0.0, 1.0);
}

// How much of the pixel is inside the rounded rectangle: the distance from its centre to
// the nearest point of the rectangle inset by the radius, against the radius.
@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let r = mask.radius;
    let centre = clamp(position.xy, vec2<f32>(r, r), mask.size - vec2<f32>(r, r));
    let coverage = clamp(r - length(position.xy - centre) + 0.5, 0.0, 1.0);
    return vec4<f32>(coverage, coverage, coverage, coverage);
}
";

impl shader::Pipeline for MaskPipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fluxer window corners"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluxer window corners"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(MASK_BYTES),
                },
                count: None,
            }],
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fluxer window corners"),
            size: MASK_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fluxer window corners"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fluxer window corners"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        // What is in the frame, times the coverage: colour and alpha alike, so the
        // pre-multiplied pixels stay pre-multiplied and become (0, 0, 0, 0) outside the curve.
        let multiply = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::Src,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fluxer window corners"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: multiply,
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::SrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        MaskPipeline {
            pipeline,
            uniforms,
            bind_group,
            size: (0, 0),
        }
    }
}

impl shader::Primitive for CornerMask {
    type Pipeline = MaskPipeline;

    fn prepare(
        &self,
        pipeline: &mut MaskPipeline,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        _bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        let size = viewport.physical_size();
        pipeline.size = (size.width, size.height);
        // Frame sizes are far below 2^24, where `f32` stops being exact.
        #[expect(clippy::cast_precision_loss, reason = "frame sizes are small integers")]
        let values = [
            size.width as f32,
            size.height as f32,
            self.radius * viewport.scale_factor(),
            0.0,
        ];
        let mut bytes = [0u8; MASK_BYTES as usize];
        for (chunk, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
            *chunk = value.to_ne_bytes();
        }
        queue.write_buffer(&pipeline.uniforms, 0, &bytes);
    }

    fn draw(&self, pipeline: &MaskPipeline, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        let (width, height) = pipeline.size;
        if width == 0 || height == 0 {
            return true;
        }
        // The whole frame, whatever bounds iced snapped the primitive to: the mask must reach
        // the last row and column.
        #[expect(clippy::cast_precision_loss, reason = "frame sizes are small integers")]
        render_pass.set_viewport(0.0, 0.0, width as f32, height as f32, 0.0, 1.0);
        render_pass.set_scissor_rect(0, 0, width, height);
        render_pass.set_pipeline(&pipeline.pipeline);
        render_pass.set_bind_group(0, &pipeline.bind_group, &[]);
        render_pass.draw(0..24, 0..1);
        true
    }
}

// Both tests draw with wgpu (on the Windows CI runner, Mesa's `opengl32.dll` next to the test
// binaries gives wgpu a GL adapter, #93).
#[cfg(test)]
mod tests {
    use iced::widget::container;
    use iced::{Background, Color, Fill};

    use super::*;
    use crate::UiMessage;
    use crate::offscreen::Offscreen;
    use crate::testing::assert_rounded_corners as assert_rounded;

    const OPAQUE: Color = Color::from_rgb(0.9, 0.2, 0.3);

    /// A window filled edge to edge.
    fn filled<'a>() -> Element<'a, UiMessage> {
        container(iced::widget::space())
            .width(Fill)
            .height(Fill)
            .style(|_: &Theme| container::Style {
                background: Some(Background::Color(OPAQUE)),
                ..container::Style::default()
            })
            .into()
    }

    #[test]
    fn the_mask_makes_the_corners_transparent_at_each_scale() {
        let Some(mut offscreen) = Offscreen::try_wgpu() else {
            eprintln!("skipped: no wgpu adapter");
            return;
        };
        for scale in [1.0, 1.25, 2.0] {
            let image = offscreen.render_scaled(
                rounded(filled(), CORNER_RADIUS),
                (320, 200),
                scale,
                Color::BLACK,
            );
            assert_rounded(&image, CORNER_RADIUS * scale, &format!("scale {scale}"));
        }
        // Square without the mask: the corner pixel is opaque.
        let image = offscreen.render_scaled(filled(), (320, 200), 1.0, Color::BLACK);
        assert_eq!(image.get_pixel(0, 0)[3], 255);
    }

    /// A widget whose overlay paints the whole window, as a tooltip or the hover bar would
    /// paint a part of it.
    struct Covering;

    impl<M> Widget<M, Theme, iced::Renderer> for Covering {
        fn size(&self) -> Size<Length> {
            Size::new(Length::Fill, Length::Fill)
        }

        fn layout(
            &mut self,
            _tree: &mut Tree,
            _renderer: &iced::Renderer,
            limits: &layout::Limits,
        ) -> layout::Node {
            layout::Node::new(limits.max())
        }

        fn draw(
            &self,
            _tree: &Tree,
            _renderer: &mut iced::Renderer,
            _theme: &Theme,
            _style: &renderer::Style,
            _layout: Layout<'_>,
            _cursor: mouse::Cursor,
            _viewport: &Rectangle,
        ) {
        }

        fn overlay<'b>(
            &'b mut self,
            _tree: &'b mut Tree,
            layout: Layout<'b>,
            _renderer: &iced::Renderer,
            _viewport: &Rectangle,
            _translation: Vector,
        ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
            Some(overlay::Element::new(Box::new(Paint(layout.bounds()))))
        }
    }

    struct Paint(Rectangle);

    impl<M> overlay::Overlay<M, Theme, iced::Renderer> for Paint {
        fn layout(&mut self, _renderer: &iced::Renderer, _bounds: Size) -> layout::Node {
            layout::Node::new(self.0.size())
        }

        fn draw(
            &self,
            renderer: &mut iced::Renderer,
            _theme: &Theme,
            _style: &renderer::Style,
            layout: Layout<'_>,
            _cursor: mouse::Cursor,
        ) {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: layout.bounds(),
                    ..renderer::Quad::default()
                },
                Color::from_rgb(0.1, 0.8, 0.2),
            );
        }
    }

    #[test]
    fn an_overlay_over_a_corner_is_cut_too() {
        let Some(mut offscreen) = Offscreen::try_wgpu() else {
            eprintln!("skipped: no wgpu adapter");
            return;
        };
        let view: Element<'_, UiMessage> = Element::new(Covering);
        let image =
            offscreen.render_scaled(rounded(view, CORNER_RADIUS), (320, 200), 1.25, Color::BLACK);
        // The overlay's colour fills the window, and its corners are cut.
        assert!(
            image.get_pixel(160, 100)[1] > 180,
            "{:?}",
            image.get_pixel(160, 100)
        );
        assert_rounded(&image, CORNER_RADIUS * 1.25, "overlay");
    }
}
