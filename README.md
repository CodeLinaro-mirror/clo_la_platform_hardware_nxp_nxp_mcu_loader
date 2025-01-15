`nxp_mcu_loader`
================
This project is a Rust package for host access to the NXP microcontroller (MCU)
bootloader / in-system-programming (ISP) protocol. Its purpose is to load code
and configuration onto an NXP MCU.

The goal of this project is to provide a package that builds both:
* Standalone, using Cargo (supported initially)
* As part of Android, using Soong (not yet implemented)
