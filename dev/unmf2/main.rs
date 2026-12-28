use std::{
	process::Command,
	thread::sleep,
	time::{Duration, Instant},
};
use un_avatar_zenoh::{UnAvatarZenohReceiver, accepts_subject};
use un_motion_frame::*;
use un_motion_frame_zenoh::{
	local::{self, Place, Role},
	*,
};
use un_motion_runtime::{ZenohOutputConfig, ZenohOutputWorker};
use unvet_core::ports::InputReceiver;
use unvet_input_unmf_z::{ReceiverOptions, UnmfZReceiver, tracking_frame_from_unmotion_frame};

fn head(n: u64) -> UNMotionFrame {
	let mut f = UNMotionFrame::new(n);
	let a = 6f32.to_radians();
	f.body = Some(BodyMotion {
		tracking_state: TrackingState::Valid,
		confidence: 1.,
		humanoid: Some(HumanoidPose {
			root: None,
			bones: vec![BoneSample {
				bone: HumanoidBone::Head,
				transform: TransformSample {
					rotation: Some(Quatf {
						x: 0.,
						y: a.sin(),
						z: 0.,
						w: a.cos(),
					}),
					translation: None,
					scale: None,
					linear_velocity: None,
					angular_velocity: None,
				},
				confidence: 1.,
				source_index: None,
				state: SampleState::Valid,
			}],
		}),
	});
	f
}
fn main() {
	let old = legacy_z::encode_frame(&legacy::UNMotionFrame::new(41)).unwrap();
	assert_eq!(vac_motion::unmf::decode_unmfz_payload(&old).unwrap().header.sequence, 41);
	let v2 = vac_motion::unmf::encode_version(&head(42), 2).unwrap();
	assert!(legacy_z::decode_frame(&v2).is_err());
	assert_eq!(
		legacy_z::decode_frame(&vac_motion::unmf::encode_version(&head(42), 1).unwrap())
			.unwrap()
			.header
			.sequence,
		42
	);
	println!("1.1 -> 2 OK, 2 -> 1.1 via v1 OK, raw protobuf to 1.1 rejected");
	let mut child = Command::new(std::env::args().nth(1).unwrap())
		.args(["--ignored", "isolated_companion_peer", "--nocapture"])
		.spawn()
		.unwrap();
	let place = Place::new(format!("unc-test-{}", child.id()), 8).unwrap();
	let receiver = || local::open_in(&place, &[], Role::Receiver, None).unwrap().session;
	let una = |base: &str| {
		UnAvatarZenohReceiver::declare_with_backend(
			ZenohSubscriberBackend::from_session(receiver()),
			ZenohTopicStrategy::new(base, TopicMode::Frame),
		)
		.unwrap()
	};
	let mut vet = UnmfZReceiver::new(ReceiverOptions {
		base_key_expr: "trial/driver".into(),
		place: place.clone(),
		..Default::default()
	});
	vet.connect().unwrap();
	let mut sender = ZenohSessionBackend::from_session(local::open_in(&place, &[], Role::Sender, None).unwrap().session);
	let driver = una("trial/driver");
	let partner = una("trial/partner");
	let strategy = ZenohTopicStrategy::new("trial/driver", TopicMode::Frame).with_schema_major(1);
	let mut old_backend = ZenohSubscriberBackend::from_session(receiver());
	let old_sub = Subscriber::declare(&mut old_backend, strategy).unwrap();
	let legacy_head = legacy_z::decode_frame(&encode_frame_v1(&head(6001)).unwrap().unwrap()).unwrap();
	let old_bytes = legacy_z::encode_frame(&legacy_head).unwrap();
	let mut legacy_seen = [false; 3];
	for _ in 0..150 {
		sender.put("trial/driver/v1", &old_bytes).unwrap();
		sleep(Duration::from_millis(25));
		if let Some(f) = vet.poll_frame() {
			assert!((f.head_yaw_deg.abs() - 12.).abs() < 0.2);
			legacy_seen[0] = true;
		}
		for f in driver.drain_available(64) {
			assert_eq!(f.header.sequence, 6001);
			legacy_seen[1] = true;
		}
		if old_sub.try_recv_frame().unwrap().is_some() {
			legacy_seen[2] = true;
		}
		if legacy_seen == [true; 3] {
			break;
		}
	}
	assert_eq!(legacy_seen, [true; 3]);
	println!("1.1 encoded /v1 head -> VET, UNA, explicit v1 subscriber OK");
	sleep(Duration::from_millis(150));
	while old_sub.try_recv_message().is_some() {}
	assert!(partner.drain_available(64).is_empty());
	let mut tx = ZenohOutputWorker::open(ZenohOutputConfig {
		place: place.clone(),
		..ZenohOutputConfig::new("trial/driver")
	})
	.unwrap();
	let mut phases = [false; 3];
	let mut seen = [false; 2];
	let start = Instant::now();
	for n in 1..501 {
		tx.send_frame(head(n).into()).unwrap();
		sleep(Duration::from_millis(25));
		if let Some(f) = vet.poll_frame() {
			assert!((f.head_yaw_deg.abs() - 12.).abs() < 0.2, "yaw {}", f.head_yaw_deg);
			seen[0] = true
		}
		for f in driver.drain_available(64) {
			assert!(accepts_subject(&f, None));
			assert!(f.body.is_some());
			seen[1] = true
		}
		for f in partner.drain_available(64) {
			assert!(accepts_subject(&f, Some("trial/partner")));
			assert!(!accepts_subject(&f, None) && !accepts_subject(&f, Some("trial/driver")));
			assert!(tracking_frame_from_unmotion_frame(&f).is_none());
			assert!(f.body.is_some() && f.face.as_ref().unwrap().expressions.iter().any(|e| e.value == 0.75));
			let m = f.mouth.unwrap();
			assert_eq!(m.origin, MouthOrigin::Speech);
			phases[if m.closed == 1. {
				1
			} else if m.vowels[0] == 0.6 {
				0
			} else {
				assert_eq!(m.state, MouthState::Silent);
				2
			}] = true;
		}
		if phases == [true; 3] && seen == [true; 2] {
			break;
		}
	}
	println!(
		"vet/una={seen:?}, UNC->UNA open/close/release={phases:?}, elapsed={:?}",
		start.elapsed()
	);
	assert!(old_sub.try_recv_message().is_none());
	drop(tx);
	let mut both = ZenohOutputWorker::open(ZenohOutputConfig {
		v1: true,
		stream_id: Some("dual".into()),
		place: place.clone(),
		..ZenohOutputConfig::new("trial/driver")
	})
	.unwrap();
	let mut dual = [false; 2];
	for n in 7000..7150 {
		both.send_frame(head(n).into()).unwrap();
		sleep(Duration::from_millis(25));
		if let Some(msg) = old_sub.try_recv_message() {
			assert!(legacy_z::decode_frame(&msg.payload).unwrap().header.stream_id.as_deref() == Some("dual"));
			dual[0] = true;
		}
		if driver
			.drain_available(64)
			.iter()
			.any(|f| f.header.stream_id.as_deref() == Some("dual"))
		{
			dual[1] = true;
		}
		if dual == [true; 2] {
			break;
		}
	}
	assert_eq!(dual, [true; 2]);
	println!("UNM v2 default no /v1; sender restart with v1 enabled -> legacy decoder + UNA OK");
	let mut stop = head(9999);
	stop.header.stream_id = Some("stop".into());
	let mut direct = Publisher::new(sender).with_strategy(ZenohTopicStrategy::new("trial/driver", TopicMode::Frame));
	for _ in 0..100 {
		if child.try_wait().unwrap().is_some() {
			break;
		}
		direct.send(&stop).unwrap();
		sleep(Duration::from_millis(40));
	}
	assert!(child.wait().unwrap().success());
	assert_eq!(seen, [true; 2]);
	assert_eq!(phases, [true; 3]);
}
