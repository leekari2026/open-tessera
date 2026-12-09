//! 文本文件解码：UTF-8（含 BOM）与 GBK。
//!
//! 导入向导要读用户从 Excel / 老系统导出的 CSV，GBK 仍然常见。
//! 这里不引第三方编码库：Windows 上用系统代码页 936 解码，其他平台
//! 退回 UTF-8（失败时替换非法字节）。

/// 解码结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedText {
    pub text: String,
    /// `utf-8` / `utf-8-bom` / `gbk`。
    pub encoding: &'static str,
}

/// 自动识别并解码：BOM UTF-8 → UTF-8 → GBK → 有损 UTF-8。
pub fn decode(bytes: &[u8]) -> DecodedText {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return DecodedText {
            text: String::from_utf8_lossy(&bytes[3..]).into_owned(),
            encoding: "utf-8-bom",
        };
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return DecodedText {
            text: text.to_string(),
            encoding: "utf-8",
        };
    }
    if let Some(text) = decode_gbk(bytes) {
        return DecodedText {
            text,
            encoding: "gbk",
        };
    }
    DecodedText {
        text: String::from_utf8_lossy(bytes).into_owned(),
        encoding: "utf-8",
    }
}

fn decode_gbk(bytes: &[u8]) -> Option<String> {
    // encoding_rs 自带 GBK 解码表，Windows 和 macOS/Linux 行为一致。
    let (text, _, had_errors) = encoding_rs::GBK.decode(bytes);
    if had_errors {
        return None;
    }
    Some(text.into_owned())
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn strips_utf8_bom() {
        let bytes = [0xEF, 0xBB, 0xBF, b'a', b'b'];
        let decoded = decode(&bytes);
        assert_eq!(decoded.text, "ab");
        assert_eq!(decoded.encoding, "utf-8-bom");
    }

    #[test]
    fn plain_utf8() {
        let decoded = decode("姓名,备注\n张三,ok".as_bytes());
        assert_eq!(decoded.encoding, "utf-8");
        assert!(decoded.text.contains("张三"));
    }

    #[test]
    fn decodes_gbk() {
        // 「中文」的 GBK 编码。
        let bytes = [0xD6, 0xD0, 0xCE, 0xC4];
        let decoded = decode(&bytes);
        assert_eq!(decoded.text, "中文");
        assert_eq!(decoded.encoding, "gbk");
    }

    #[test]
    fn invalid_utf8_falls_back_without_panicking() {
        let decoded = decode(&[0xFF, 0xFE, 0x00]);
        assert!(!decoded.text.is_empty());
    }
}
