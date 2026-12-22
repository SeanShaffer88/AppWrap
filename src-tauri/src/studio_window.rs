use tauri::{LogicalSize, PhysicalPosition, PhysicalSize, WebviewWindow};

#[derive(Debug, PartialEq, Eq)]
struct Axis {
    start: i32,
    inner_size: u32,
    inner_capacity: u32,
}

fn fit_axis(start: i32, outer: u32, inner: u32, work_start: i32, work_size: u32) -> Axis {
    let frame = outer.saturating_sub(inner);
    let fitted_outer = outer.min(work_size);
    let min_start = i64::from(work_start);
    let max_start = min_start + i64::from(work_size - fitted_outer);
    Axis {
        // Monitor coordinates may be negative in a multi-display layout.
        start: i64::from(start).clamp(min_start, max_start) as i32,
        inner_size: fitted_outer.saturating_sub(frame).max(1),
        inner_capacity: work_size.saturating_sub(frame).max(1),
    }
}

pub fn fit_to_work_area(window: &WebviewWindow) -> tauri::Result<()> {
    let monitor = match window.current_monitor()? {
        Some(monitor) => monitor,
        None => match window.primary_monitor()? {
            Some(monitor) => monitor,
            None => return Ok(()),
        },
    };
    let work = monitor.work_area();
    let scale = monitor.scale_factor();
    if work.size.width == 0 || work.size.height == 0 || !scale.is_finite() || scale <= 0.0 {
        return Ok(());
    }
    let start = window.outer_position()?;
    let outer = window.outer_size()?;
    let inner = window.inner_size()?;
    if inner.width == 0 || inner.height == 0 {
        return Ok(());
    }
    let x = fit_axis(
        start.x,
        outer.width,
        inner.width,
        work.position.x,
        work.size.width,
    );
    let y = fit_axis(
        start.y,
        outer.height,
        inner.height,
        work.position.y,
        work.size.height,
    );
    // The compact Studio layout is tested at 430 × 330 logical pixels.
    // Relax the window's old minimum before fitting its original bounds.
    window.set_min_size(Some(LogicalSize::new(
        430.0_f64.min(f64::from(x.inner_capacity) / scale),
        330.0_f64.min(f64::from(y.inner_capacity) / scale),
    )))?;
    if (x.inner_size, y.inner_size) != (inner.width, inner.height) {
        window.set_size(PhysicalSize::new(x.inner_size, y.inner_size))?;
    }
    if (x.start, y.start) != (start.x, start.y) {
        window.set_position(PhysicalPosition::new(x.start, y.start))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fully_visible_default_window_stays_in_place() {
        assert_eq!(
            fit_axis(100, 820, 820, 0, 1024),
            Axis {
                start: 100,
                inner_size: 820,
                inner_capacity: 1024
            }
        );
    }

    #[test]
    fn fits_scaled_window_inside_short_work_area() {
        assert_eq!(
            fit_axis(10, 1230, 1230, 0, 1024),
            Axis {
                start: 0,
                inner_size: 1024,
                inner_capacity: 1024
            }
        );
        assert_eq!(
            fit_axis(0, 908, 900, 0, 696),
            Axis {
                start: 0,
                inner_size: 688,
                inner_capacity: 688
            }
        );
    }

    #[test]
    fn keeps_negative_display_coordinates_and_non_client_frame() {
        assert_eq!(
            fit_axis(-250, 620, 600, -1280, 1280),
            Axis {
                start: -620,
                inner_size: 600,
                inner_capacity: 1260
            }
        );
    }
}
