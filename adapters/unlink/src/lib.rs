//! Only the selected AI link can publish to this dedicated route.
use un_motion_frame_link::{
	Output, Result, link,
	motion::{
		MouthOrigin, Subject, SubjectKind, UNMotionFrame,
		live::{Channel, Controls},
	},
};
pub struct Companion {
	out: Output,
	subject: Subject,
	topic: String,
}
impl Companion {
	pub fn new(route: &str, subject_id: &str, sender: String) -> Result<Self> {
		let topic = route.trim_end_matches('/');
		if topic == "un-motion/frame" || topic.is_empty() || topic.contains('*') {
			return Err(std::io::ErrorKind::InvalidInput.into());
		}
		let subject = Subject {
			kind: SubjectKind::Companion,
			id: Some(subject_id.into()),
		};
		Ok(Self {
			out: Output::new(subject.clone(), sender, None)?,
			subject,
			topic: topic.into(),
		})
	}
	pub fn expose(&self, routes: &mut link::Routes) -> Result<()> {
		self.out.expose(routes, &self.topic)
	}
	/// Convert a frame composed for this legacy path or the migrated stable ID.
	pub fn publish(&mut self, mut f: UNMotionFrame) -> Result<u64> {
		if f.subject.kind != SubjectKind::Companion
			|| (f.subject != self.subject && f.subject.id.as_deref() != Some(&self.topic))
			|| f.mouth.as_ref().is_some_and(|m| m.origin != MouthOrigin::Speech)
		{
			return Err(std::io::ErrorKind::InvalidInput.into());
		}
		f.subject.clone_from(&self.subject);
		self.out.send(f, Controls::default())
	}
	/// End playback without resetting a smile, blink or gesture.
	pub fn end_speech(&mut self) -> Result<u64> {
		self.out.release(&[Channel::Speech])
	}
	pub fn end_gesture(&mut self, channels: &[Channel]) -> Result<u64> {
		if channels.iter().any(|c| matches!(c, Channel::Speech | Channel::Voice)) {
			return Err(std::io::ErrorKind::InvalidInput.into());
		}
		self.out.release(channels)
	}
}

/// Read the migrated document directly so an older settings struct cannot drop subject_id.
pub fn from_link(doc: &toml_edit::DocumentMut, name: &str, sender: String) -> Result<Companion> {
	let bad = || std::io::Error::from(std::io::ErrorKind::InvalidData);
	let link = doc
		.get("un_avatar")
		.and_then(|a| a.get("links"))
		.and_then(|l| l.get(name))
		.ok_or_else(bad)?;
	let caps = link.get("capabilities").and_then(|c| c.as_array()).ok_or_else(bad)?;
	if !caps.iter().any(|v| v.as_str() == Some("ai_control")) {
		return Err(bad());
	}
	let cfg = link.get("unmfz").ok_or_else(bad)?;
	if cfg.get("schema_major").is_some_and(|v| v.as_integer() != Some(2))
		|| cfg.get("topic_mode").is_some_and(|v| v.as_str() != Some("frame"))
	{
		return Err(bad());
	}
	let read = |k: &str| cfg.get(k).and_then(|v| v.as_str()).ok_or_else(bad);
	Companion::new(read("base_key_expr")?, read("subject_id")?, sender)
}
