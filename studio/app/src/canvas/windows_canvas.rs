use super::CanvasHandle;
use gpui::{div, img, prelude::*, AnyElement, Context, ObjectFit, RenderImage, Window};
use psf_studio_render::{Captured, CapturedPixels};
use std::sync::Arc;

fn image(frame: Captured) -> Option<Arc<RenderImage>> {
    let CapturedPixels::Bgra8(pixels) = frame.pixels else {
        return None;
    };
    let image = image::RgbaImage::from_raw(frame.width, frame.height, pixels)?;
    // GPUI interprets these bytes as BGRA for its sprite atlas.
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(image)
    ])))
}

pub(super) type FrameSender = async_channel::Sender<Arc<RenderImage>>;

/// Delivers frames to this window. The renderer replaces any queued frame
/// so a slow window always receives the newest one.
pub(super) fn frames<V: 'static>(
    window: &Window,
    cx: &Context<V>,
    image_slot: fn(&mut V) -> &mut Option<Arc<RenderImage>>,
) -> FrameSender {
    let (sender, receiver) = async_channel::bounded(1);
    cx.spawn_in(window, async move |view, cx| {
        while let Ok(image) = receiver.recv().await {
            if view
                .update_in(cx, |view, window, cx| {
                    if let Some(old) = image_slot(view).replace(image) {
                        let _ = window.drop_image(old);
                    }
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
    sender
}

pub(super) fn publish(frames: &FrameSender, frame: Option<Captured>) {
    if let Some(image) = frame.and_then(image) {
        let _ = frames.force_send(image);
    }
}

pub(super) fn element(
    canvas: &CanvasHandle,
    image: Option<&Arc<RenderImage>>,
) -> Option<AnyElement> {
    if let Some(error) = canvas.read(|shared| shared.readout.error.clone()) {
        return Some(
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .child(format!("The canvas could not render. {error}"))
                .into_any_element(),
        );
    }
    image.map(|image| {
        img(image.clone())
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .object_fit(ObjectFit::Fill)
            .into_any_element()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_image_keeps_bgra_channels_and_pixel_dimensions() {
        let pixels = vec![0, 32, 255, 255, 255, 32, 0, 255];
        let image = image(Captured {
            width: 2,
            height: 1,
            pixels: CapturedPixels::Bgra8(pixels.clone()),
        })
        .expect("BGRA frame");
        assert_eq!(image.as_bytes(0), Some(pixels.as_slice()));
        assert_eq!(image.size(0), gpui::size(2.into(), 1.into()));
    }

    #[test]
    fn each_window_receives_only_its_latest_frame() {
        let (main, main_images) = async_channel::bounded(1);
        let (second, second_images) = async_channel::bounded(1);
        let pixel = |blue| {
            Some(Captured {
                width: 1,
                height: 1,
                pixels: CapturedPixels::Bgra8(vec![blue, 0, 0, 255]),
            })
        };

        publish(&main, pixel(10));
        publish(&second, pixel(20));
        publish(&second, pixel(30));
        let main_image = main_images.try_recv().unwrap();
        assert_eq!(main_image.as_bytes(0), Some(&[10, 0, 0, 255][..]));
        let second_image = second_images.try_recv().unwrap();
        assert_eq!(second_image.as_bytes(0), Some(&[30, 0, 0, 255][..]));
        assert!(second_images.is_empty());
    }
}
