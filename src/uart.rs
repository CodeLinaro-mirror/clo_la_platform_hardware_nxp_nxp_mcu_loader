use crate::transport::Transport;
use std::io;
use std::path::Path;
use std::time::Duration;

pub const DEFAULT_BAUD_RATE: u32 = 57600;

// See comment on spi::IRQ_WAIT_TIMEOUT
const TIMEOUT: Duration = Duration::from_secs(1);

pub struct UartTransport {
    port: Box<dyn serialport::SerialPort>,
}

impl Transport for UartTransport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<()> {
        self.port.read_exact(buf)
    }

    fn write(&mut self, buf: &[u8]) -> io::Result<()> {
        self.port.write_all(buf)
    }

    fn is_polling(&self) -> bool {
        true
    }
}

impl UartTransport {
    pub fn new(path: impl AsRef<Path>, baud_rate: Option<u32>) -> io::Result<Self> {
        let path = path.as_ref().to_str().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Path is not valid unicode")
        })?;
        let baud_rate = baud_rate.unwrap_or(DEFAULT_BAUD_RATE);

        let port = serialport::new(path, baud_rate)
            .timeout(TIMEOUT)
            .preserve_dtr_on_open() // TIOCMBIS -> ENOTTY on pts
            .open()?;

        Ok(Self { port })
    }
}
