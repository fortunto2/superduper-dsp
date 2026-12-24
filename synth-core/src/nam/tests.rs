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

#[test]
fn nam_model_dispatch_picks_arch() {
    let json = r#"{"architecture":"FooBar","config":{},"weights":[]}"#;
    let f = load_from_json(json).unwrap();
    match NamModel::from_nam_file(&f) {
        Err(NamError::UnsupportedArch(s)) => assert_eq!(s, "FooBar"),
        _ => panic!("expected UnsupportedArch"),
    }
}
