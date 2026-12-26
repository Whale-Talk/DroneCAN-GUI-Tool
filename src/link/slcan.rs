//! SLCAN 标准帧使用 CR 结尾。适配器 CLI 扩展用 CRLF，响应依次为回显、正文、ETX。
//! 不能用同步读行等待 CLI 完成，否则设备配置时会丢失并发的 CAN 帧。
use super::{
    AtomicBool, Duration, Frame, Instant, Reply, SPEEDS, SerialPort, check_active, command, io,
    parse_slcan, slcan_line,
};
use std::sync::mpsc::Sender;

struct Pending {
    query: String,
    lines: Vec<String>,
    echo: bool,
    sent: Instant,
}

#[derive(Default)]
struct Reader {
    partial: Vec<u8>,
    overflow: bool,
    cr: bool,
    pending: Option<Pending>,
}
impl Reader {
    fn feed(&mut self, bytes: &[u8], mut push: impl FnMut(Frame), replies: &Sender<Reply>) {
        for &ch in bytes {
            if self.cr {
                self.cr = false;
                self.complete(ch == b'\n', &mut push, replies);
                if ch == b'\n' {
                    continue;
                }
            }
            match ch {
                b'\r' => {
                    // 无 CLI 请求时无需等待下一个字节。
                    if self.pending.is_some() {
                        self.cr = true
                    } else {
                        self.complete(false, &mut push, replies)
                    }
                }
                7 => {
                    self.partial.clear();
                    self.overflow = false;
                }
                b'\n' => (),
                _ if self.partial.len() < 2048 => self.partial.push(ch),
                _ => self.overflow = true,
            }
        }
    }
    fn complete(&mut self, cli: bool, push: &mut impl FnMut(Frame), replies: &Sender<Reply>) {
        if !self.overflow {
            if let Some(frame) = parse_slcan(&self.partial) {
                push(frame);
            } else if cli && let Some(p) = &mut self.pending {
                if !p.echo {
                    p.echo = self.partial == p.query.as_bytes();
                } else if self.partial == [3] {
                    let p = self.pending.take().unwrap();
                    let _ = replies.send(Reply::Cli {
                        query: p.query,
                        lines: p.lines,
                    });
                } else if p.lines.len() < 1024 {
                    p.lines
                        .push(String::from_utf8_lossy(&self.partial).into_owned());
                } else {
                    self.pending = None;
                    let _ = replies.send(Reply::Error("适配器应答过长，已取消本次查询".into()));
                }
            }
        }
        self.partial.clear();
        self.overflow = false;
    }
}

pub(super) struct Slcan {
    port: Box<dyn SerialPort>,
    rx: Reader,
    replies: Sender<Reply>,
}
impl Slcan {
    pub fn open(
        mut port: Box<dyn SerialPort>,
        speed: usize,
        replies: Sender<Reply>,
        stop: &AtomicBool,
    ) -> io::Result<Self> {
        if speed >= SPEEDS.len() {
            return Err(io::Error::other("无效的 SLCAN 波特率代码"));
        }
        // LAWICEL 初始化顺序与 pydronecan 一致。
        for attempt in 0..4 {
            check_active(stop)?;
            let _ = command(&mut *port, "", stop);
            for _ in 0..10 {
                check_active(stop)?;
                std::thread::sleep(Duration::from_millis(10));
            }
            check_active(stop)?;
            port.clear(serialport::ClearBuffer::Input)?;
            let _ = command(&mut *port, "C", stop);
            match command(&mut *port, &format!("S{speed}"), stop)
                .and_then(|_| command(&mut *port, "O", stop))
            {
                Ok(()) => break,
                Err(e) if attempt == 3 => return Err(e),
                Err(_) => continue,
            }
        }
        let mut driver = Self {
            port,
            rx: Reader::default(),
            replies,
        };
        let _ = command(&mut *driver.port, "F", stop);
        for _ in 0..10 {
            check_active(stop)?;
            std::thread::sleep(Duration::from_millis(10));
        }
        check_active(stop)?;
        driver.port.clear(serialport::ClearBuffer::Input)?;
        Ok(driver)
    }
    pub fn cli(&mut self, query: String) -> io::Result<()> {
        if self.rx.pending.is_some() {
            return Err(io::Error::other("适配器正在处理上一条命令"));
        }
        if query.trim().is_empty()
            || query.len() > 512
            || query.starts_with(' ')
            || !query.bytes().all(|v| v == b' ' || v.is_ascii_graphic())
        {
            return Err(io::Error::other(
                "命令必须是单行可打印 ASCII，最长 512 字节",
            ));
        }
        self.port.write_all(format!("{query}\r\n").as_bytes())?;
        self.port.flush()?;
        self.rx.pending = Some(Pending {
            query,
            lines: vec![],
            echo: false,
            sent: Instant::now(),
        });
        Ok(())
    }
    pub fn recv(&mut self, mut push: impl FnMut(Frame)) -> io::Result<()> {
        if self
            .rx
            .pending
            .as_ref()
            .is_some_and(|p| p.sent.elapsed() > Duration::from_secs(2))
        {
            self.rx.pending = None;
            if self.rx.cr {
                self.rx.complete(false, &mut push, &self.replies);
                self.rx.cr = false;
            }
            let _ = self.replies.send(Reply::Error(
                "命令超时，请确认适配器支持 SLCAN CLI 扩展".into(),
            ));
        }
        let mut b = [0; 8192];
        let n = (self.port.bytes_to_read()? as usize).clamp(1, b.len());
        let n = self.port.read(&mut b[..n])?;
        self.rx.feed(&b[..n], push, &self.replies);
        Ok(())
    }
    pub fn send(&mut self, f: &Frame) -> io::Result<()> {
        self.port.write_all(slcan_line(f).as_bytes())
    }
}

impl Drop for Slcan {
    fn drop(&mut self) {
        let _ = self.port.write_all(&b"C\r".repeat(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cli_preserves_interleaved_can_frames() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut reader = Reader {
            pending: Some(Pending {
                query: "stat".to_string(),
                sent: Instant::now(),
                echo: false,
                lines: vec![],
            }),
            ..Default::default()
        };
        let mut frames = vec![];
        for bytes in
            b"noise\r\nstat\r\nt12320405\rbus.errors: 1\r\nT1234ABCD1fe\r\x03\r\n".chunks(2)
        {
            reader.feed(bytes, |f| frames.push(f), &tx);
        }
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].data, [4, 5]);
        assert_eq!(frames[1].id, 0x1234abcd);
        let Reply::Cli { query, lines } = rx.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(query, "stat");
        assert_eq!(lines, ["bus.errors: 1"]);
    }
}
