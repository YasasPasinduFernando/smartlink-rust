//! Simple chart data helpers for DrawingArea (no animation).

/// Named series of Y samples (X is index order).
#[derive(Debug, Clone, Default)]
pub struct ChartSeries {
    pub label: String,
    pub values: Vec<f64>,
}

/// Downsample by averaging buckets so charts stay readable with large histories.
pub fn downsample_f64(values: &[f64], max_points: usize) -> Vec<f64> {
    if values.is_empty() || max_points == 0 {
        return Vec::new();
    }
    if values.len() <= max_points {
        return values.to_vec();
    }
    let bucket = (values.len() as f64 / max_points as f64).ceil() as usize;
    let mut out = Vec::with_capacity(max_points);
    let mut i = 0;
    while i < values.len() && out.len() < max_points {
        let end = (i + bucket).min(values.len());
        let slice = &values[i..end];
        let sum: f64 = slice.iter().copied().sum();
        out.push(sum / slice.len() as f64);
        i = end;
    }
    out
}

/// Map history of switch successes (1.0) / failures (0.0) into chart points.
pub fn switch_success_series(successes: &[bool], max_points: usize) -> Vec<f64> {
    let vals: Vec<f64> = successes
        .iter()
        .map(|ok| if *ok { 1.0 } else { 0.0 })
        .collect();
    downsample_f64(&vals, max_points)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downsample_shrinks() {
        let v: Vec<f64> = (0..100).map(|i| i as f64).collect();
        let d = downsample_f64(&v, 10);
        assert!(d.len() <= 10);
        assert!(!d.is_empty());
    }

    #[test]
    fn downsample_preserves_small() {
        let v = vec![1.0, 2.0, 3.0];
        assert_eq!(downsample_f64(&v, 10), v);
    }
}
