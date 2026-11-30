//! The fake engine's answers that run until they are ended: `sleep` (a minute, for the cancel
//! tests, and `contract`, which the launcher must never wait on) and `pad-bridge` (WEB-PADBRIDGE:
//! each stdin line echoed into the bridge's log, then `fake pad bridge: end` when stdin closes);
//! and `doctor`, whose one failing check the Settings and status tests read.

pub fn sleep() -> i32 {
    std::thread::sleep(std::time::Duration::from_secs(60));
    0
}

pub fn pad_bridge() -> i32 {
    let lines = std::io::stdin().lines().map_while(Result::ok);
    lines.for_each(|l| println!("fake pad bridge: {l}"));
    println!("fake pad bridge: end");
    0
}

pub fn doctor() -> i32 {
    println!(
        "ok   CPU: AVX2, FMA, BMI2 (the game code is built for x86-64-v3)\r\n     toolchain: clang + Visual Studio's libraries (MSVC ABI)\r"
    );
    println!(
        "ok   Vulkan loader (vulkan-1.dll)\r\nFAIL Vulkan device: Old GPU - Vulkan 1.2.0, driver 1.0 (the engine needs Vulkan 1.3: update the graphics driver)\r"
    );
    println!("ok   free disk for builds (C:\\nxrs): 120.5 GB\r");
    1
}
