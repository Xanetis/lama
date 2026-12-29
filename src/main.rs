// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

// A GUI program: no console window, in any build. (Messages go to the log
// file, SPEC section 15.)
#![windows_subsystem = "windows"]

fn main() {
    lama::startup::start();
}
