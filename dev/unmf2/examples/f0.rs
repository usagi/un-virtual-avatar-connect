//! F0 observations. No device, profile or network access.
use rosc::{
	OscBundle, OscMessage, OscPacket,
	OscType::{self, Float, Int},
};
use un_motion_frame::*;
use vac_motion::unmf::{unmf_to_vmc_motion_frame, vmc_motion_frame_to_unmf};
fn msg(t: &str, args: Vec<OscType>) -> OscPacket {
	OscPacket::Message(OscMessage {
		addr: format!("/VMC/Ext/{t}"),
		args,
	})
}
fn bone(name: &str) -> OscPacket {
	msg(
		"Bone/Pos",
		vec![
			OscType::String(name.into()),
			Float(0.),
			Float(0.),
			Float(0.),
			Float(0.1),
			Float(0.2),
			Float(0.),
			Float(0.95f32.sqrt()),
		],
	)
}
fn report(label: &str, f: &UNMotionFrame) {
	println!(
		"{label} v{} {:?}/{:?} {:?} body={:?} fingers={} expressions={} mouth={} subject={:?} sender={:?}",
		f.header.version_major,
		f.header.coordinate_space,
		f.header.handedness,
		f.header.timestamp_basis,
		f.body.as_ref().map(|b| b.tracking_state),
		f.left_hand.as_ref().map_or(0, |h| h.fingers.len()),
		f.face.as_ref().map_or(0, |f| f.expressions.len()),
		f.mouth.is_some(),
		f.subject.kind,
		f.sender_id
	);
}
fn main() {
	let mut decoder = un_motion_input_vmc::VmcPacketDecoder::new("f0");
	let mut assembler = un_avatar_vmc::VmcMotionAssembler::default();
	let mut saved = None;
	for (i, (name, content)) in [
		(
			"head+finger+Val",
			vec![
				bone("Head"),
				bone("LeftIndexProximal"),
				bone("LeftIndexIntermediate"),
				bone("LeftIndexDistal"),
				msg("Blend/Val", vec![OscType::String("LookLeft".into()), Float(0.6)]),
			],
		),
		("Apply", vec![msg("Blend/Apply", vec![])]),
		("OK=0+head", vec![msg("OK", vec![Int(0)]), bone("Head")]),
		(
			"OK=1+head+Val+Apply",
			vec![
				msg("OK", vec![Int(1)]),
				bone("Head"),
				msg("Blend/Val", vec![OscType::String("LookLeft".into()), Float(0.6)]),
				msg("Blend/Apply", vec![]),
			],
		),
	]
	.into_iter()
	.enumerate()
	{
		let packet = OscPacket::Bundle(OscBundle {
			timetag: (0, 1).into(),
			content,
		});
		let bytes = rosc::encoder::encode(&packet).unwrap();
		println!("-- {name}");
		let t = i as u64 + 1;
		let input = decoder.decode_datagram(&bytes, t).unwrap().unwrap();
		println!("UNM decoder (before accumulator) Apply={} OK={:?}", input.blend_apply, input.ok);
		let motion = un_motion_runtime::vmc_input_frame_to_unmotion_frame(&input, t);
		report("UNM function", &motion);
		for event in &un_avatar_vmc::decode_vmcp_osc_bytes(&bytes).unwrap() {
			assembler.apply_event(event)
		}
		let una = assembler.to_un_motion_frame(t, t);
		report("UNA", &una);
		if i == 0 {
			saved = Some(una)
		}
		let connect = vmc_motion_frame_to_unmf(&vac_motion::parse_vmc_payload(&bytes).unwrap(), t);
		report("UNC", &connect);
		for (label, converted) in [("UNM function", motion), ("UNC", connect)] {
			let frame = un_motion_frame_zenoh::decode_frame(&un_motion_frame_zenoh::encode_frame(&converted).unwrap()).unwrap();
			println!(
				"VET via {label} {:?}",
				unvet_input_unmf_z::tracking_frame_from_unmotion_frame(&frame).map(|x| (x.head_yaw_deg, x.left_eye_yaw_deg))
			);
		}
		println!(
			"VET head/eye yaw={:?}",
			unvet_input_vmc_osc::parse_tracking_frame_from_packet(&packet, t).map(|x| (x.head_yaw_deg, x.left_eye_yaw_deg))
		);
	}
	let eye = msg("Blend/Val", vec![OscType::String("LookLeft".into()), Float(0.6)]);
	for packet in [bone("Head"), eye] {
		println!(
			"VET separate {:?}",
			unvet_input_vmc_osc::parse_tracking_frame_from_packet(&packet, 10).map(|x| (x.head_yaw_deg, x.left_eye_yaw_deg))
		);
	}
	let mut f = saved.unwrap();
	f.mouth = Some(MouthMotion {
		origin: MouthOrigin::Speech,
		state: MouthState::Active,
		vowels: [0.6, 0., 0., 0., 0.],
		closed: 0.,
		age_ns: Some(12),
	});
	f.sender_id = Some("host".into());
	f.subject = Subject {
		kind: SubjectKind::Companion,
		id: Some("partner".into()),
	};
	report("original", &f);
	let wire = un_motion_frame_zenoh::encode_frame(&f).unwrap();
	report("UNMF2", &un_motion_frame_zenoh::decode_frame(&wire).unwrap());
	let vmc = unmf_to_vmc_motion_frame(&f);
	println!("UNC out {:?}", vmc.osc_messages.iter().map(|m| &m.address).collect::<Vec<_>>());
	report("UNC roundtrip", &vmc_motion_frame_to_unmf(&vmc, 7));
	let packets = un_motion_output_vmc::vmc_packets_for_frame(&f);
	let mut messages = Vec::new();
	for datagram in un_motion_output_vmc::encode_vmc_datagrams(packets).unwrap() {
		messages.extend(vac_motion::parse_vmc_payload(&datagram).unwrap().osc_messages);
	}
	for m in messages {
		println!("UNM out {} {:?}", m.address, m.args.first());
	}
	use un_motion_record::clip::{Clip, ClipWriter, Now, Play, Player};
	let mut writer = ClipWriter::new(Vec::new(), true).unwrap();
	writer.write(0, &f).unwrap();
	writer.write(33_333_333, &f).unwrap();
	let data = writer.finish().unwrap();
	let clip = Clip::read(&data[..]).unwrap();
	let mut player = Player::new(
		clip,
		Play {
			start: 0,
			end: None,
			repeat: false,
		},
	)
	.unwrap();
	let Now::Next(sample) = player.at(0).unwrap() else {
		panic!("missing clip sample")
	};
	report("clip", &sample);
	println!(
		"sources={} expression index={:?}",
		sample.sources.len(),
		sample
			.face
			.as_ref()
			.and_then(|face| face.expressions.first())
			.and_then(|e| e.source_index)
	);

	f.subject = Default::default();
	// Synthetic UNMotion-space reference used only for the v1 roundtrip below.
	f.header.coordinate_space = CoordinateSpace::UNMotion;
	let bytes = un_motion_frame_zenoh::encode_frame_v1(&f).unwrap().unwrap();
	let old = legacy_z::decode_frame(&bytes).unwrap();
	report("v1 wire upgraded", &un_motion_frame_zenoh::decode_frame_v1(&bytes).unwrap());
	let data = rmp_serde::to_vec_named(&old).unwrap();
	let stream = [(data.len() as u32).to_le_bytes().as_slice(), &data].concat();
	let record = un_motion_record::decode_framed_stream(&stream[..]).unwrap();
	let json = vac_motion::unmf::unmf_from_json_value(&serde_json::to_value(old).unwrap()).unwrap();
	let sent = un_motion_frame_zenoh::decode_frame(&un_motion_frame_zenoh::encode_frame(&json).unwrap()).unwrap();
	for (name, frame) in [
		("source", &f),
		("UNM v1 recording", &record[0]),
		("UNC v1 JSON", &json),
		("UNC JSON to wire", &sent),
	] {
		report(name, frame);
		println!(
			"finger={:?} metadata={}",
			frame
				.left_hand
				.as_ref()
				.and_then(|h| h.fingers.first())
				.and_then(|f| f.joints.first())
				.and_then(|j| j.rotation.as_ref()),
			frame.metadata.schema_version
		);
	}
	for file in [
		"assets/avatar-poses/compact-greeting/greeting-hand.unmf.json",
		"assets/avatar-poses/compact-greeting/neutral.unmf.json",
		"flowgraph.example/avatar-pose-asset/pose.unmf.json",
		"flowgraph.example/avatar-pose-asset/neutral.unmf.json",
	] {
		let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(file);
		let value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
		match vac_motion::unmf::unmf_from_json_value(&value) {
			Ok(frame) => report(file, &frame),
			Err(e) => println!("{file} ERROR {e}"),
		}
	}
}
