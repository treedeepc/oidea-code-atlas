//! 流式累计传输与待解析事件分别计量；协议包装和推理分片不占正文额度。
//! SDK 的 SSE Parser 没有缓冲上限，因此在喂入解析器前检查跨读取块的完整事件边界。

pub(super) const MAX_JSON_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_SSE_TRANSFER_BYTES: usize = 32 * 1024 * 1024;
const MAX_SSE_EVENT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub(super) struct SseBudget {
    received: usize,
    event_bytes: usize,
    line_bytes: usize,
    after_cr: bool,
}

impl SseBudget {
    pub(super) fn check_chunk(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.received = self.received.saturating_add(bytes.len());
        if self.received > MAX_SSE_TRANSFER_BYTES {
            return Err("AI_LIMIT: 流式传输累计超过 32 MiB 限制".into());
        }
        for &byte in bytes {
            // 与 SDK 一致：跨块的 CRLF 是一个换行，不能把尾部 LF 当作空行
            // 提前清零多条 data 行累计的事件大小。累计传输仍包含所有原始字节。
            if self.after_cr {
                self.after_cr = false;
                if byte == b'\n' {
                    if self.event_bytes != 0 {
                        self.add_event_byte()?;
                    }
                    continue;
                }
            }
            self.add_event_byte()?;
            match byte {
                b'\r' | b'\n' => {
                    self.after_cr = byte == b'\r';
                    if self.line_bytes == 0 {
                        self.event_bytes = 0;
                    }
                    self.line_bytes = 0;
                }
                _ => self.line_bytes += 1,
            }
        }
        Ok(())
    }

    fn add_event_byte(&mut self) -> Result<(), String> {
        self.event_bytes = self.event_bytes.saturating_add(1);
        if self.event_bytes > MAX_SSE_EVENT_BYTES {
            return Err("AI_LIMIT: 单个 SSE 事件超过 2 MiB 限制".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_endings_split_across_reads_preserve_event_boundaries() {
        for ending in ["\n", "\r", "\r\n"] {
            let mut budget = SseBudget::default();
            let first = format!("data: 第一行{ending}");
            for byte in first.as_bytes() {
                budget.check_chunk(&[*byte]).unwrap();
            }
            assert_eq!(budget.event_bytes, first.len());
            let second = format!("data: 第二行{ending}");
            for byte in second.as_bytes() {
                budget.check_chunk(&[*byte]).unwrap();
            }
            assert_eq!(budget.event_bytes, first.len() + second.len());
            for byte in ending.as_bytes() {
                budget.check_chunk(&[*byte]).unwrap();
            }
            assert_eq!(budget.event_bytes, 0, "{ending:?}");
            budget.check_chunk(b"data: next").unwrap();
            assert_eq!(budget.event_bytes, b"data: next".len());
        }
    }

    #[test]
    fn unterminated_line_and_multiline_event_cannot_grow_past_the_budget() {
        let mut line = SseBudget::default();
        line.check_chunk(&vec![b'x'; MAX_SSE_EVENT_BYTES]).unwrap();
        assert!(
            line.check_chunk(b"x")
                .unwrap_err()
                .contains("单个 SSE 事件")
        );

        let mut multiline = SseBudget::default();
        let data = b"data: x\r\n";
        for _ in 0..(MAX_SSE_EVENT_BYTES / data.len()) {
            multiline.check_chunk(data).unwrap();
        }
        assert!(
            multiline
                .check_chunk(data)
                .unwrap_err()
                .contains("单个 SSE 事件")
        );
    }

    #[test]
    fn complete_small_events_share_a_larger_but_finite_transfer_budget() {
        // 不构造巨型响应：用正常空行分帧的小块重复验证精确累计边界。
        let mut budget = SseBudget::default();
        let block = b": keepalive\n\n".repeat(4096);
        while budget.received + block.len() <= MAX_SSE_TRANSFER_BYTES {
            budget.check_chunk(&block).unwrap();
        }
        let remaining = MAX_SSE_TRANSFER_BYTES - budget.received;
        budget.check_chunk(&vec![b'\n'; remaining]).unwrap();
        assert_eq!(budget.received, MAX_SSE_TRANSFER_BYTES);
        assert_eq!(budget.event_bytes, 0);
        assert!(
            budget
                .check_chunk(b"\n")
                .unwrap_err()
                .contains("流式传输累计")
        );
    }
}
