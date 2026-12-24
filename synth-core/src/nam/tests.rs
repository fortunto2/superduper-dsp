use super::*;
use std::path::PathBuf;

fn standard_default_net() -> WaveNet {
    // Tiny smoke-test net mirroring the NAM Standard topology.
    let stacks = vec![
        LayerArrayParams {
            input_size: 1,
            condition_size: 1,
            channels: 4,
            bottleneck: 4,
            head_size: 4,
            head_kernel_size: 1,
            head_bias: false,
            kernel: 3,
            dilations: vec![1, 2, 4, 8],
            gating_mode: GatingMode::None,
            activation: Activation::Tanh,
            secondary_activation: Activation::Sigmoid,
            layer1x1_active: true,
            head1x1_out_channels: None,
        },
        LayerArrayParams {
            input_size: 4,
            condition_size: 1,
            channels: 4,
            bottleneck: 4,
            head_size: 1,
            head_kernel_size: 1,
            head_bias: true,
            kernel: 3,
            dilations: vec![1, 2, 4, 8],
            gating_mode: GatingMode::None,
            activation: Activation::Tanh,
            secondary_activation: Activation::Sigmoid,
            layer1x1_active: true,
            head1x1_out_channels: None,
        },
    ];
    let mut net = WaveNet::from_params(1, &stacks, 0.02);
    net.hand_tune_tube_preamp();
    net
}

#[test]
fn wavenet_produces_finite_output_on_sine() {
    let mut net = standard_default_net();
    for n in 0..512 {
        let x = (n as f32 * 0.1).sin() * 0.3;
        let y = net.process(x);
        assert!(y.is_finite() && y.abs() < 10.0, "y={y} at n={n}");
    }
}

#[test]
fn weight_count_for_standard_matches_reference() {
    // wavenet_a1_standard.nam: 2 stacks, channels=[16,8], head_size=[8,1],
    // dilations 10 each, head_bias=[false, true], layer1x1 active.
    let stacks = vec![
        LayerArrayParams {
            input_size: 1, condition_size: 1, channels: 16, bottleneck: 16,
            head_size: 8, head_kernel_size: 1, head_bias: false,
            kernel: 3,
            dilations: vec![1,2,4,8,16,32,64,128,256,512],
            gating_mode: GatingMode::None, activation: Activation::Tanh,
            secondary_activation: Activation::Sigmoid,
            layer1x1_active: true, head1x1_out_channels: None,
        },
        LayerArrayParams {
            input_size: 16, condition_size: 1, channels: 8, bottleneck: 8,
            head_size: 1, head_kernel_size: 1, head_bias: true,
            kernel: 3,
            dilations: vec![1,2,4,8,16,32,64,128,256,512],
            gating_mode: GatingMode::None, activation: Activation::Tanh,
            secondary_activation: Activation::Sigmoid,
            layer1x1_active: true, head1x1_out_channels: None,
        },
    ];
    let net = WaveNet::from_params(1, &stacks, 0.02);
    // 1 trailing head_scale, + per-stack params.
    assert_eq!(net.param_count(), 13802);
}

#[test]
fn loads_reference_wavenet_a1_standard_nam() {
    let home = match std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        Ok(h) => PathBuf::from(h),
        Err(_) => { eprintln!("skip: no HOME/USERPROFILE set"); return; }
    };
    let p: PathBuf = home.join(".superduper-dsp/nam/wavenet_a1_standard.nam");
    if !p.exists() {
        eprintln!("skip: reference .nam not present at {:?}", p);
        return;
    }
    let s = std::fs::read_to_string(&p).expect("read");
    let f = load_from_json(&s).expect("parse");
    let mut net = WaveNet::from_nam_file(&f).expect("build wavenet");
    // Pre-warm + smoke audio: drive a 200 Hz sine through ~5000 samples.
    for n in 0..5000 {
        let x = (n as f32 / 48_000.0 * 2.0 * std::f32::consts::PI * 200.0).sin() * 0.3;
        let y = net.process(x);
        assert!(y.is_finite(), "non-finite at {n}: y={y}");
    }
}

#[test]
fn wavenet_rejects_lstm() {
    let json = r#"{"architecture":"LSTM","config":{},"weights":[]}"#;
    let file = load_from_json(json).unwrap();
    match WaveNet::from_nam_file(&file) {
        Err(NamError::UnsupportedArch(_)) => {}
        other => panic!("expected UnsupportedArch, got {:?}", other.is_ok()),
    }
}

#[test]
fn lstm_weight_count_for_example_matches_reference() {
    // example lstm.nam: 1 layer, input_size=1, hidden_size=3, out_channels=1
    // W: 4*3 × (1+3) = 48, b: 4*3 = 12, h: 3, c: 3, head_w: 3, head_b: 1
    // total = 48 + 12 + 3 + 3 + 3 + 1 = 70
    let lstm = Lstm::new(1, 1, 1, 1, 3);
    assert_eq!(lstm.param_count(), 70);
}

#[test]
fn loads_reference_lstm_example_nam() {
    let home = match std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
        Ok(h) => PathBuf::from(h),
        Err(_) => { eprintln!("skip: no HOME/USERPROFILE set"); return; }
    };
    let p: PathBuf = home.join(".superduper-dsp/nam/lstm_example.nam");
    if !p.exists() {
        eprintln!("skip: reference .nam not present at {:?}", p);
        return;
    }
    let s = std::fs::read_to_string(&p).expect("read");
    let f = load_from_json(&s).expect("parse");
    let mut net = NamModel::from_nam_file(&f).expect("build");
    assert_eq!(net.arch_name(), "LSTM");
    for n in 0..5000 {
        let x = (n as f32 / 48_000.0 * 2.0 * std::f32::consts::PI * 200.0).sin() * 0.3;
        let y = net.process(x);
        assert!(y.is_finite(), "non-finite at {n}: y={y}");
    }
}

/// Build a model with as many (constant) weights as its config asks for, so a bad
/// shape is judged by the shape check and never by the weight count.
fn build(architecture: &str, config: serde_json::Value) -> Result<NamModel, NamError> {
    let mut file = NamFile {
        version: None,
        architecture: architecture.into(),
        config,
        metadata: None,
        weights: Vec::new(),
    };
    loop {
        match NamModel::from_nam_file(&file) {
            Err(NamError::WeightCountMismatch { expected, .. }) => file.weights.resize(expected, 0.01),
            other => return other,
        }
    }
}

/// Two stacks shaped like a Standard capture, small; `edit` changes one of them.
fn two_stacks(stack: usize, edit: serde_json::Value) -> serde_json::Value {
    let layer = |input: usize, channels: usize, head: usize, bias: bool| {
        serde_json::json!({
            "input_size": input, "condition_size": 1, "channels": channels, "kernel_size": 3,
            "dilations": [1, 2], "activation": "Tanh", "gated": false,
            "head_size": head, "head_bias": bias,
        })
    };
    let mut cfg = serde_json::json!({
        "head": null, "head_scale": 0.02,
        "layers": [layer(1, 8, 4, false), layer(8, 4, 1, true)],
    });
    for (k, v) in edit.as_object().unwrap() {
        cfg["layers"][stack][k] = v.clone();
    }
    cfg
}

#[test]
fn shapes_that_would_panic_in_process_are_load_errors() {
    use serde_json::json;
    let head1x1 = |n: usize| json!({"head1x1": {"active": true, "out_channels": n}});
    let bad = [
        ("head1x1 narrower than the bottleneck", "WaveNet", two_stacks(1, head1x1(2))),
        ("no layer1x1, narrow bottleneck", "WaveNet", two_stacks(0, json!({"bottleneck": 4, "layer1x1": {"active": false}}))),
        ("head grows between stacks", "WaveNet", two_stacks(1, json!({"head_size": 6}))),
        ("stack input too wide", "WaveNet", two_stacks(1, json!({"input_size": 9}))),
        ("head size 0", "WaveNet", two_stacks(1, json!({"head_size": 0}))),
        ("kernel 0", "WaveNet", two_stacks(0, json!({"kernel_size": 0}))),
        ("no input channel", "WaveNet", json!({"in_channels": 0, "head_scale": 1.0, "layers": []})),
        ("LSTM without an output", "LSTM", json!({"num_layers": 1, "input_size": 1, "hidden_size": 3, "out_channels": 0})),
    ];
    for (what, arch, cfg) in bad {
        match build(arch, cfg) {
            Err(NamError::Unsupported(_)) => {}
            Err(e) => panic!("{what}: wrong error {e}"),
            Ok(mut net) => panic!("{what}: loaded, plays {}", net.process(0.1)),
        }
    }
}

#[test]
fn valid_shapes_still_load_and_play() {
    use serde_json::json;
    let head1x1 = |n: usize| json!({"head1x1": {"active": true, "out_channels": n}});
    let good = [
        ("Standard two-stack, heads 4 then 1", "WaveNet", two_stacks(0, json!({}))),
        ("head1x1 as wide as the bottleneck", "WaveNet", two_stacks(1, head1x1(4))),
        ("head1x1 wider than the bottleneck", "WaveNet", two_stacks(1, head1x1(6))),
        ("no layer1x1", "WaveNet", two_stacks(1, json!({"layer1x1": {"active": false}}))),
        ("narrow bottleneck with layer1x1", "WaveNet", two_stacks(0, json!({"bottleneck": 4}))),
        ("LSTM", "LSTM", json!({"num_layers": 2, "input_size": 1, "hidden_size": 3})),
    ];
    for (what, arch, cfg) in good {
        let mut net = build(arch, cfg).unwrap_or_else(|e| panic!("{what}: {e}"));
        for n in 0..64 {
            let y = net.process((n as f32 * 0.1).sin() * 0.3);
            assert!(y.is_finite(), "{what}: {y} at {n}");
        }
    }
}

#[test]
fn nam_model_dispatch_picks_arch() {
    let json = r#"{"architecture":"FooBar","config":{},"weights":[]}"#;
    let f = load_from_json(json).unwrap();
    match NamModel::from_nam_file(&f) {
        Err(NamError::UnsupportedArch(s)) => assert_eq!(s, "FooBar"),
        _ => panic!("expected UnsupportedArch"),
    }
}
