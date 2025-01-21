use crate::transport::Transport;
use spidev::{SpiModeFlags, Spidev, SpidevOptions};
use std::io;
use std::io::{Read, Write};

pub struct SpiTransport {
    spi: Spidev,
}

impl Transport for SpiTransport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<()> {
        let n = self.spi.read(buf)?;
        if n != buf.len() {
            // This should never happen.
            return Err(io::Error::other(format!(
                "spidev short read: {} != {}",
                n,
                buf.len()
            )));
        }
        Ok(())
    }

    fn write(&mut self, buf: &[u8]) -> io::Result<()> {
        let n = self.spi.write(buf)?;
        if n != buf.len() {
            // This should never happen.
            return Err(io::Error::other(format!(
                "spidev short write: {} != {}",
                n,
                buf.len()
            )));
        }
        Ok(())
    }

    fn is_polling(&self) -> bool {
        true
    }
}

impl SpiTransport {
    pub fn new(path: std::path::PathBuf, max_speed_hz: u32) -> io::Result<Self> {
        log::info!("Opening {} @ {} Hz", path.display(), max_speed_hz);
        let mut spi = Spidev::open(path)?;

        //  RT500RM 18.7.2.9.1 Introduction
        // "needs to be configured to Mode 3 and 8 data bits mode"
        let options = SpidevOptions::new()
            .bits_per_word(8)
            .max_speed_hz(max_speed_hz)
            .mode(SpiModeFlags::SPI_MODE_3)
            .build();
        spi.configure(&options)?;

        Ok(Self { spi })
    }
}
