use super::*;

// Explicit sizes are pixel budgets, not a maximum long edge. These presets
// preserve exact ratios and never round past the provider's area ceiling.
const RATIOS: &[&str] = &[
    "auto", "1:1", "16:9", "9:16", "4:3", "3:4", "3:2", "2:3", "5:4", "4:5", "21:9", "9:21", "2:1",
    "1:2", "7:9", "9:7",
];

impl Operation {
    pub(super) fn resolutions(self) -> &'static [&'static str] {
        match self {
            Self::WanText => &["auto", "1K", "2K", "4K", "custom"],
            Self::WanEdit => &["auto", "1K", "2K", "custom"],
            _ => &["auto", "1K", "1.5K", "2K", "custom"],
        }
    }

    pub(super) fn declare_sizes(self, props: &mut Value) {
        props["resolution"] = json!({"type":"string","enum":self.resolutions(),"default":"auto"});
        props["aspectRatio"] = json!({"type":"string","enum":RATIOS,"default":"auto"});
    }

    pub(super) fn output_size(
        self,
        input: &Value,
    ) -> Result<Option<alloc::string::String>, (&'static str, &'static str)> {
        let ratio = input["aspectRatio"].as_str().unwrap_or("auto");
        if !RATIOS.contains(&ratio) {
            return Err(("/aspectRatio", "请选择支持的画幅"));
        }
        let size = input["size"].as_str().unwrap_or("auto");
        // Preserve explicit dimensions from 1.3.0 drafts without a tier.
        let tier =
            input["resolution"]
                .as_str()
                .unwrap_or(if size == "auto" { "auto" } else { "custom" });
        if !self.resolutions().contains(&tier) {
            return Err(("/resolution", "请选择当前操作支持的分辨率"));
        }
        if tier == "auto" && ratio == "auto" {
            return Ok((self == Self::ZImageText).then(|| "1024*1536".into()));
        }
        if self.wan() && ratio == "auto" && tier != "custom" {
            return Ok(Some(tier.into()));
        }
        let (w, h) = if tier == "custom" {
            if ratio != "auto" {
                return Err(("/aspectRatio", "自定义宽高时请选择自动画幅"));
            }
            let positive = |s: &str| s.parse::<u64>().ok().filter(|v| *v > 0 && *v <= 99999);
            size.split_once(['*', 'x', 'X'])
                .and_then(|(a, b)| Some((positive(a)?, positive(b)?)))
                .ok_or(("/size", "请填写宽x高，例如 1920x1080"))?
        } else {
            let scale = match tier {
                "1.5K" => 1536,
                "2K" => 2048,
                "4K" => 4096,
                "auto" if self.wan() => 2048,
                _ => 1024,
            };
            let (a, b) = if ratio == "auto" {
                (1u64, 1u64)
            } else {
                let (x, y) = ratio
                    .split_once(':')
                    .ok_or(("/aspectRatio", "请选择支持的画幅"))?;
                let parse = |v: &str| {
                    v.parse::<u64>()
                        .ok()
                        .filter(|&n| n > 0)
                        .ok_or(("/aspectRatio", "画幅无效"))
                };
                (parse(x)?, parse(y)?)
            };
            let unit = (scale * scale / (a * b)).isqrt() / 8 * 8;
            (a * unit, b * unit)
        };
        if !self.pixel_range().contains(&(w * h)) {
            return Err(("/size", "尺寸须在百炼支持的像素面积范围内"));
        }
        if self != Self::ZImageText && w.max(h) > 8 * w.min(h) {
            return Err(("/size", "图像尺寸的长短边比不能超过 8:1"));
        }
        Ok(Some(format!("{w}*{h}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_advertised_size_is_valid() {
        for op in OPERATIONS {
            for &tier in op.resolutions() {
                if tier == "custom" {
                    continue;
                }
                for &ratio in RATIOS {
                    let result = op
                        .output_size(&json!({"resolution":tier,"aspectRatio":ratio}))
                        .unwrap();
                    if ratio == "auto" {
                        continue;
                    }
                    let s = result.unwrap();
                    let (w, h) = s.split_once('*').unwrap();
                    let (a, b) = ratio.split_once(':').unwrap();
                    let num = |s: &str| s.parse::<u64>().unwrap();
                    assert_eq!(num(w) * num(b), num(h) * num(a));
                }
            }
            assert_eq!(
                op.output_size(&json!({"resolution":"4K"})).is_ok(),
                op == Operation::WanText
            );
            assert_eq!(
                op.output_size(&json!({"resolution":"custom","size":"1920x1080"}))
                    .unwrap()
                    .as_deref(),
                Some("1920*1080")
            );
            assert!(op.output_size(&json!({"resolution":"custom"})).is_err());
            assert!(op
                .output_size(&json!({"resolution":"custom","size":"512x512","aspectRatio":"16:9"}))
                .is_err());
            assert_eq!(
                op.output_size(&json!({"resolution":"2K","size":"768*768","aspectRatio":"1:1"}))
                    .unwrap()
                    .as_deref(),
                Some("2048*2048")
            );
        }
    }
}
