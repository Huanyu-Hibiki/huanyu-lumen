mod mac_host;

use bytemuck::{Pod, Zeroable};
use mac_host::{HostInspection, MacPreviewHostHandles, SlotReadback};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};
use tauri::{LogicalSize, Manager, Size, State};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    time_sec: f32,
    drag_x: f32,
    drag_y: f32,
    aspect: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RenderMode {
    Continuous,
    EventDriven,
}

struct PendingDrag {
    x: f32,
    y: f32,
    arrived_at: Instant,
    reply: mpsc::SyncSender<DragAck>,
}

#[derive(Debug, Clone, Serialize)]
struct DragAck {
    ipc_to_cpu_submit_ms: f64,
    ipc_to_gpu_done_ms: f64,
    gpu_wait_ms: f64,
    frame_seq: u64,
}

struct SharedRenderState {
    width: u32,
    height: u32,
    drag_x: f32,
    drag_y: f32,
    mode: RenderMode,
    pending_drag: Option<PendingDrag>,
    recording_frames: bool,
    frame_intervals_ms: Vec<f64>,
    last_frame_at: Option<Instant>,
    total_frames: u64,
    adapter_name: String,
    adapter_backend: String,
    surface_format: String,
    present_mode: String,
}

struct RenderSync {
    state: Mutex<SharedRenderState>,
    wake: Condvar,
    shutdown: AtomicBool,
}

struct AppState {
    host: Arc<MacPreviewHostHandles>,
    inspection: HostInspection,
    render: Arc<RenderSync>,
    bench_secs: u64,
    interactive: bool,
    report_path: PathBuf,
    screenshot_path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
struct BenchConfig {
    bench_secs: u64,
    interactive: bool,
    inspection: HostInspection,
}

#[derive(Debug, Clone, Serialize)]
struct ThroughputStats {
    duration_secs: f64,
    surface_size: [u32; 2],
    frames: usize,
    fps: f64,
    interval_p50_ms: f64,
    interval_p95_ms: f64,
    interval_p99_ms: f64,
    interval_max_ms: f64,
    over_20ms_count: usize,
    over_33ms_count: usize,
    process_cpu_pct: f64,
    max_rss_mb: f64,
    adapter_name: String,
    adapter_backend: String,
    surface_format: String,
    present_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DragSummary {
    mode: String,
    samples: usize,
    js_roundtrip_p50_ms: f64,
    js_roundtrip_p95_ms: f64,
    js_roundtrip_max_ms: f64,
    cpu_submit_p50_ms: f64,
    cpu_submit_p95_ms: f64,
    cpu_submit_max_ms: f64,
    gpu_done_p50_ms: f64,
    gpu_done_p95_ms: f64,
    gpu_done_max_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WebGpuProbe {
    navigator_gpu: bool,
    adapter_ok: bool,
    device_ok: bool,
    canvas_ctx_ok: bool,
    adapter_info: serde_json::Value,
    raf_fps: f64,
    error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FocusImeProbe {
    input_focused: bool,
    document_has_focus: bool,
    composition_events_received: bool,
    text_value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FullReport {
    hardware: String,
    macos_version: String,
    host_inspection: serde_json::Value,
    throughput: serde_json::Value,
    drag_continuous: DragSummary,
    drag_event_driven: DragSummary,
    alignment_checks: Vec<serde_json::Value>,
    webgpu_probe: WebGpuProbe,
    focus_ime_probe: FocusImeProbe,
    screenshot_result: serde_json::Value,
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn process_cpu_time_secs() -> f64 {
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut usage) == 0 {
            let user = usage.ru_utime.tv_sec as f64 + usage.ru_utime.tv_usec as f64 / 1e6;
            let sys = usage.ru_stime.tv_sec as f64 + usage.ru_stime.tv_usec as f64 / 1e6;
            user + sys
        } else {
            0.0
        }
    }
}

fn process_max_rss_mb() -> f64 {
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut usage) == 0 {
            // On macOS, ru_maxrss is in bytes.
            usage.ru_maxrss as f64 / (1024.0 * 1024.0)
        } else {
            0.0
        }
    }
}

fn spawn_metal_render_thread(metal_layer_ptr: usize, render: Arc<RenderSync>) {
    std::thread::Builder::new()
        .name("e5-mac-metal-render".into())
        .spawn(move || {
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends: wgpu::Backends::METAL,
                ..Default::default()
            });
            let surface = unsafe {
                instance
                    .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(
                        metal_layer_ptr as *mut c_void,
                    ))
                    .expect("create CoreAnimationLayer wgpu surface")
            };
            let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            }))
            .expect("Metal adapter available on Apple Silicon");

            let adapter_info = adapter.get_info();
            let (device, queue) = pollster::block_on(adapter.request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("e5-mac-device"),
                    ..Default::default()
                },
                None,
            ))
            .expect("request wgpu device");

            let caps = surface.get_capabilities(&adapter);
            let format = caps
                .formats
                .iter()
                .copied()
                .find(|f| *f == wgpu::TextureFormat::Bgra8UnormSrgb)
                .unwrap_or(caps.formats[0]);
            let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
                wgpu::PresentMode::Fifo
            } else {
                caps.present_modes[0]
            };

            {
                let mut st = render.state.lock().unwrap();
                st.adapter_name = adapter_info.name.clone();
                st.adapter_backend = format!("{:?}", adapter_info.backend);
                st.surface_format = format!("{format:?}");
                st.present_mode = format!("{present_mode:?}");
            }

            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("e5-mac-shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
            });

            let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("e5-mac-uniforms"),
                size: std::mem::size_of::<Uniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group_layout =
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("e5-mac-bgl"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    }],
                });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("e5-mac-bg"),
                layout: &bind_group_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buf.as_entire_binding(),
                }],
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("e5-mac-pl"),
                bind_group_layouts: &[&bind_group_layout],
                push_constant_ranges: &[],
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("e5-mac-pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });

            let mut configured = (0u32, 0u32);
            let t0 = Instant::now();

            while !render.shutdown.load(Ordering::Relaxed) {
                let (w, h, drag_x, drag_y, pending_drag) = {
                    let mut st = render.state.lock().unwrap();
                    if st.mode == RenderMode::EventDriven && st.pending_drag.is_none() {
                        let (guard, _) = render
                            .wake
                            .wait_timeout(st, Duration::from_millis(50))
                            .unwrap();
                        st = guard;
                        if st.mode == RenderMode::EventDriven && st.pending_drag.is_none() {
                            continue;
                        }
                    }
                    let drag = st.pending_drag.take();
                    if let Some(ref d) = drag {
                        st.drag_x = d.x;
                        st.drag_y = d.y;
                    }
                    (st.width, st.height, st.drag_x, st.drag_y, drag)
                };

                if w == 0 || h == 0 {
                    std::thread::sleep(Duration::from_millis(8));
                    continue;
                }

                if configured != (w, h) {
                    surface.configure(
                        &device,
                        &wgpu::SurfaceConfiguration {
                            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                            format,
                            width: w,
                            height: h,
                            present_mode,
                            desired_maximum_frame_latency: 2,
                            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
                            view_formats: vec![],
                        },
                    );
                    configured = (w, h);
                }

                let frame = match surface.get_current_texture() {
                    Ok(f) => f,
                    Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                        configured = (0, 0);
                        continue;
                    }
                    Err(wgpu::SurfaceError::Timeout) => continue,
                    Err(e) => {
                        eprintln!("surface error: {e:?}");
                        continue;
                    }
                };
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let uniforms = Uniforms {
                    time_sec: t0.elapsed().as_secs_f32(),
                    drag_x,
                    drag_y,
                    aspect: w as f32 / h.max(1) as f32,
                };
                queue.write_buffer(&uniform_buf, 0, bytemuck::bytes_of(&uniforms));

                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("e5-mac-enc"),
                });
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("e5-mac-pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        occlusion_query_set: None,
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(&pipeline);
                    pass.set_bind_group(0, &bind_group, &[]);
                    pass.draw(0..3, 0..1);
                }

                let submitted_at = Instant::now();
                let sub_idx = queue.submit(std::iter::once(encoder.finish()));

                if let Some(drag) = pending_drag {
                    let gpu_wait_start = Instant::now();
                    device.poll(wgpu::Maintain::WaitForSubmissionIndex(sub_idx));
                    let gpu_done_at = Instant::now();
                    frame.present();
                    let seq = {
                        let mut st = render.state.lock().unwrap();
                        st.total_frames += 1;
                        st.total_frames
                    };
                    let _ = drag.reply.send(DragAck {
                        ipc_to_cpu_submit_ms: submitted_at
                            .duration_since(drag.arrived_at)
                            .as_secs_f64()
                            * 1000.0,
                        ipc_to_gpu_done_ms: gpu_done_at
                            .duration_since(drag.arrived_at)
                            .as_secs_f64()
                            * 1000.0,
                        gpu_wait_ms: gpu_done_at
                            .duration_since(gpu_wait_start)
                            .as_secs_f64()
                            * 1000.0,
                        frame_seq: seq,
                    });
                } else {
                    frame.present();
                    let now = Instant::now();
                    let mut st = render.state.lock().unwrap();
                    st.total_frames += 1;
                    if st.recording_frames {
                        if let Some(prev) = st.last_frame_at {
                            st.frame_intervals_ms
                                .push(now.duration_since(prev).as_secs_f64() * 1000.0);
                        }
                        st.last_frame_at = Some(now);
                    }
                }
            }
        })
        .expect("spawn metal render thread");
}

#[tauri::command]
fn get_bench_config(state: State<'_, AppState>) -> BenchConfig {
    BenchConfig {
        bench_secs: state.bench_secs,
        interactive: state.interactive,
        inspection: state.inspection.clone(),
    }
}

#[tauri::command]
fn sync_preview_slot(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    dpr: f64,
) -> Result<SlotReadback, String> {
    let host = Arc::clone(&state.host);
    let (tx, rx) = mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        let res = unsafe { mac_host::place_preview_slot_on_main(&host, x, y, width, height, dpr) };
        let _ = tx.send(res);
    })
    .map_err(|e| e.to_string())?;
    let (pw, ph, readback) = rx.recv().map_err(|e| e.to_string())??;
    {
        let mut st = state.render.state.lock().unwrap();
        st.width = pw;
        st.height = ph;
    }
    state.render.wake.notify_all();
    Ok(readback)
}

#[tauri::command]
fn resize_main_window(app: tauri::AppHandle, width: f64, height: f64) -> Result<(), String> {
    let win = app
        .get_webview_window("main")
        .ok_or("main window not found")?;
    win.set_size(Size::Logical(LogicalSize::new(width, height)))
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn run_throughput_phase(
    state: State<'_, AppState>,
    duration_secs: u64,
) -> Result<ThroughputStats, String> {
    let render = Arc::clone(&state.render);
    tauri::async_runtime::spawn_blocking(move || {
        {
            let mut st = render.state.lock().unwrap();
            st.mode = RenderMode::Continuous;
            st.frame_intervals_ms.clear();
            st.last_frame_at = None;
            st.recording_frames = true;
        }
        render.wake.notify_all();

        let cpu_before = process_cpu_time_secs();
        let wall_start = Instant::now();
        std::thread::sleep(Duration::from_secs(duration_secs));
        let wall_elapsed = wall_start.elapsed().as_secs_f64();
        let cpu_after = process_cpu_time_secs();

        let (mut intervals, surface_size, adapter_name, adapter_backend, surface_format, present_mode) = {
            let mut st = render.state.lock().unwrap();
            st.recording_frames = false;
            (
                std::mem::take(&mut st.frame_intervals_ms),
                [st.width, st.height],
                st.adapter_name.clone(),
                st.adapter_backend.clone(),
                st.surface_format.clone(),
                st.present_mode.clone(),
            )
        };

        let frames = intervals.len();
        let fps = frames as f64 / wall_elapsed.max(1e-6);
        let over_20ms_count = intervals.iter().filter(|&&ms| ms > 20.0).count();
        let over_33ms_count = intervals.iter().filter(|&&ms| ms > 33.0).count();
        intervals.sort_by(|a, b| a.total_cmp(b));

        ThroughputStats {
            duration_secs: wall_elapsed,
            surface_size,
            frames,
            fps,
            interval_p50_ms: percentile(&intervals, 0.50),
            interval_p95_ms: percentile(&intervals, 0.95),
            interval_p99_ms: percentile(&intervals, 0.99),
            interval_max_ms: intervals.last().copied().unwrap_or(0.0),
            over_20ms_count,
            over_33ms_count,
            process_cpu_pct: ((cpu_after - cpu_before) / wall_elapsed.max(1e-6)) * 100.0,
            max_rss_mb: process_max_rss_mb(),
            adapter_name,
            adapter_backend,
            surface_format,
            present_mode,
        }
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn set_render_mode(state: State<'_, AppState>, mode: RenderMode) {
    let mut st = state.render.state.lock().unwrap();
    st.mode = mode;
    drop(st);
    state.render.wake.notify_all();
}

#[tauri::command]
async fn drag_probe(state: State<'_, AppState>, x: f32, y: f32) -> Result<DragAck, String> {
    let arrived_at = Instant::now();
    let render = Arc::clone(&state.render);
    tauri::async_runtime::spawn_blocking(move || {
        let (tx, rx) = mpsc::sync_channel(1);
        {
            let mut st = render.state.lock().unwrap();
            st.pending_drag = Some(PendingDrag {
                x,
                y,
                arrived_at,
                reply: tx,
            });
        }
        render.wake.notify_all();
        rx.recv_timeout(Duration::from_secs(2))
            .map_err(|e| format!("drag ack timeout: {e}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn capture_screenshot(state: State<'_, AppState>) -> serde_json::Value {
    let out = &state.screenshot_path;
    if let Some(p) = out.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let wid = state.host.window_number;
    let output = std::process::Command::new("/usr/sbin/screencapture")
        .args(["-x", "-o", "-l", &wid.to_string(), out.to_str().unwrap_or("")])
        .output();
    match output {
        Ok(o) => {
            let exists = out.exists();
            let bytes = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
            serde_json::json!({
                "ok": o.status.success() && exists && bytes > 0,
                "exit_code": o.status.code(),
                "window_id": wid,
                "path": out.display().to_string(),
                "bytes": bytes,
                "stderr": String::from_utf8_lossy(&o.stderr).trim().to_string(),
            })
        }
        Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
    }
}

#[tauri::command]
fn finish_and_write_report(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    throughput: serde_json::Value,
    drag_continuous: DragSummary,
    drag_event_driven: DragSummary,
    alignment_checks: Vec<serde_json::Value>,
    webgpu_probe: WebGpuProbe,
    focus_ime_probe: FocusImeProbe,
    screenshot_result: serde_json::Value,
) -> Result<String, String> {
    let macos_version = std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|_| "unknown".into());
    let hardware = std::process::Command::new("sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|_| "Apple Silicon".into());

    let report = FullReport {
        hardware,
        macos_version,
        host_inspection: serde_json::to_value(&state.inspection).unwrap(),
        throughput,
        drag_continuous,
        drag_event_driven,
        alignment_checks,
        webgpu_probe,
        focus_ime_probe,
        screenshot_result,
    };

    if let Some(parent) = state.report_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    std::fs::write(&state.report_path, &json).map_err(|e| e.to_string())?;
    let path_str = state.report_path.display().to_string();
    println!("E5_MAC_REPORT_WRITTEN={path_str}");

    if !state.interactive {
        state.render.shutdown.store(true, Ordering::Relaxed);
        state.render.wake.notify_all();
        let app_clone = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            app_clone.exit(0);
        });
    }
    Ok(path_str)
}

fn main() {
    let bench_secs: u64 = std::env::var("E5_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60);
    let interactive = std::env::var("E5_INTERACTIVE").as_deref() == Ok("1");
    let out_dir = std::env::var("E5_OUT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("../../.scratch/e5-mac"));
    let report_path = out_dir.join("report.json");
    let screenshot_path = out_dir.join("window.png");

    tauri::Builder::default()
        .setup(move |app| {
            let win = app
                .get_webview_window("main")
                .ok_or("main webview window missing")?;
            let ns_window_ptr = win.ns_window().map_err(|e| e.to_string())?;
            let (handles, inspection) =
                unsafe { mac_host::install_preview_subview(ns_window_ptr)? };

            let render = Arc::new(RenderSync {
                state: Mutex::new(SharedRenderState {
                    width: 0,
                    height: 0,
                    drag_x: 0.5,
                    drag_y: 0.5,
                    mode: RenderMode::Continuous,
                    pending_drag: None,
                    recording_frames: false,
                    frame_intervals_ms: Vec::new(),
                    last_frame_at: None,
                    total_frames: 0,
                    adapter_name: String::new(),
                    adapter_backend: String::new(),
                    surface_format: String::new(),
                    present_mode: String::new(),
                }),
                wake: Condvar::new(),
                shutdown: AtomicBool::new(false),
            });

            spawn_metal_render_thread(handles.metal_layer_ptr, Arc::clone(&render));

            app.manage(AppState {
                host: Arc::new(handles),
                inspection,
                render,
                bench_secs,
                interactive,
                report_path,
                screenshot_path,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_bench_config,
            sync_preview_slot,
            resize_main_window,
            run_throughput_phase,
            set_render_mode,
            drag_probe,
            capture_screenshot,
            finish_and_write_report,
        ])
        .run(tauri::generate_context!())
        .expect("error running e5-mac-preview");
}
