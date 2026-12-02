use std::{ops::Deref, sync::Arc};

use bevy::{
    platform::collections::{Equivalent, HashMap, HashSet},
    reflect::Reflect,
};

use crate::{
    animation_graph::{NodeId, PinId, SourcePin, TargetPin, TimeUpdate},
    context::node_states::StateKey,
    duration_data::DurationData,
    edge_data::DataValue,
    errors::GraphError,
};

#[derive(Reflect, Clone, Default, Debug)]
pub struct NodeCache<Outputs = HashMap<(StateKey, PinId), DataValue>> {
    pub output_data: Outputs,
    /// Time update coming from the "output time" pin. Perhaps should be called "input time
    /// update".
    pub output_time_update: HashMap<StateKey, TimeUpdate>,
    /// Time updates sent back to nodes via "input time" pins
    pub input_time_updates: HashMap<(StateKey, PinId), TimeUpdate>,
    pub duration: HashMap<StateKey, DurationData>,
    /// Whether the node update is started
    pub update_started: HashSet<StateKey>,
    /// Whether the node update is completed
    pub updated: HashSet<StateKey>,
}

/// An immutable node output that can be forwarded without copying its pose.
#[derive(Reflect, Clone, Debug)]
pub enum CachedOutput {
    Inline(DataValue),
    Shared(Arc<DataValue>),
}

impl From<DataValue> for CachedOutput {
    fn from(value: DataValue) -> Self {
        if matches!(value, DataValue::Pose(_)) {
            Self::Shared(Arc::new(value))
        } else {
            Self::Inline(value)
        }
    }
}

impl Deref for CachedOutput {
    type Target = DataValue;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Inline(value) => value,
            Self::Shared(value) => value,
        }
    }
}

#[doc(hidden)]
pub type StoredNodeCache = NodeCache<CachedOutputs>;

#[derive(Reflect, Clone, Default, Debug)]
pub struct NodeCaches {
    caches: HashMap<NodeId, Arc<StoredNodeCache>>,
}

#[derive(Hash)]
struct PinLookup<'a>(StateKey, &'a str);

impl Equivalent<(StateKey, PinId)> for PinLookup<'_> {
    fn equivalent(&self, other: &(StateKey, PinId)) -> bool {
        self.0 == other.0 && self.1 == other.1.as_str()
    }
}

#[doc(hidden)]
#[derive(Reflect, Clone, Default, Debug)]
pub enum CachedOutputs {
    #[default]
    Empty,
    One((StateKey, PinId), CachedOutput),
    Table(HashMap<(StateKey, PinId), CachedOutput>),
}

impl CachedOutputs {
    fn get(&self, lookup: &PinLookup<'_>) -> Option<&CachedOutput> {
        match self {
            Self::Empty => None,
            Self::One(key, value) => lookup.equivalent(key).then_some(value),
            Self::Table(table) => table.get(lookup),
        }
    }

    fn insert(&mut self, key: (StateKey, PinId), value: CachedOutput) {
        match self {
            Self::Empty => *self = Self::One(key, value),
            Self::One(existing, output) if *existing == key => *output = value,
            Self::Table(table) => {
                table.insert(key, value);
            }
            Self::One(..) => {
                let Self::One(old_key, old_value) = std::mem::take(self) else {
                    unreachable!();
                };
                let mut table = HashMap::new();
                table.insert(old_key, old_value);
                table.insert(key, value);
                *self = Self::Table(table);
            }
        }
    }
}

impl NodeCaches {
    pub fn next_frame(&mut self) {
        self.caches.clear();
    }

    pub fn get_duration(&self, node_id: NodeId, key: StateKey) -> Result<DurationData, GraphError> {
        let error = || GraphError::DurationMissing(SourcePin::NodeTime(node_id));

        self.caches
            .get(&node_id)
            .ok_or_else(error)
            .and_then(|c| c.duration.get(&key).ok_or_else(error))
            .cloned()
    }

    pub fn set_duration(&mut self, node_id: NodeId, key: StateKey, duration: DurationData) {
        self.cache_mut(node_id).duration.insert(key, duration);
    }

    pub fn get_output_data(&self, node_id: NodeId, key: StateKey, pin: PinId) -> Option<DataValue> {
        self.get_output_data_ref(node_id, key, &pin).cloned()
    }

    /// Borrows a node's cached output without copying its key or value.
    pub fn get_output_data_ref(
        &self,
        node_id: NodeId,
        key: StateKey,
        pin: &str,
    ) -> Option<&DataValue> {
        self.get_cached_output(node_id, key, pin).map(Deref::deref)
    }

    pub fn get_cached_output(
        &self,
        node_id: NodeId,
        key: StateKey,
        pin: &str,
    ) -> Option<&CachedOutput> {
        self.caches
            .get(&node_id)
            .and_then(|c| c.output_data.get(&PinLookup(key, pin)))
    }

    pub fn set_output_data(&mut self, node_id: NodeId, key: StateKey, pin: PinId, data: DataValue) {
        self.set_cached_output(node_id, key, pin, data.into());
    }

    pub fn set_cached_output(&mut self, node_id: NodeId, key: StateKey, pin: PinId, data: CachedOutput) {
        self.cache_mut(node_id).output_data.insert((key, pin), data);
    }

    pub fn get_output_time_update(
        &self,
        node_id: NodeId,
        key: StateKey,
    ) -> Result<TimeUpdate, GraphError> {
        let error = || GraphError::TimeUpdateMissingFwd(SourcePin::NodeTime(node_id));

        self.caches
            .get(&node_id)
            .ok_or_else(error)
            .and_then(|c| c.output_time_update.get(&key).ok_or_else(error))
            .cloned()
    }

    pub fn set_output_time_update(&mut self, node_id: NodeId, key: StateKey, update: TimeUpdate) {
        self.cache_mut(node_id)
            .output_time_update
            .insert(key, update);
    }

    pub fn get_input_time_update(
        &self,
        node_id: NodeId,
        key: StateKey,
        pin: PinId,
    ) -> Result<TimeUpdate, GraphError> {
        self.get_input_time_update_by_pin(node_id, key, &pin)
    }

    pub(crate) fn get_input_time_update_by_pin(
        &self,
        node_id: NodeId,
        key: StateKey,
        pin: &str,
    ) -> Result<TimeUpdate, GraphError> {
        self.caches
            .get(&node_id)
            .and_then(|c| c.input_time_updates.get(&PinLookup(key, pin)))
            .cloned()
            .ok_or_else(|| GraphError::TimeUpdateMissingBack(TargetPin::NodeTime(node_id, pin.into())))
    }

    pub fn set_input_time_update(
        &mut self,
        node_id: NodeId,
        key: StateKey,
        pin: PinId,
        update: TimeUpdate,
    ) {
        self.cache_mut(node_id)
            .input_time_updates
            .insert((key, pin), update);
    }

    pub fn is_updated(&self, node_id: NodeId, key: StateKey) -> bool {
        self.caches
            .get(&node_id)
            .is_some_and(|c| c.updated.contains(&key))
    }

    pub fn mark_updated(&mut self, node_id: NodeId, key: StateKey) {
        self.cache_mut(node_id).updated.insert(key);
    }

    pub fn is_update_started(&self, node_id: NodeId, key: StateKey) -> bool {
        self.caches
            .get(&node_id)
            .is_some_and(|c| c.update_started.contains(&key))
    }

    pub fn mark_update_started(&mut self, node_id: NodeId, key: StateKey) {
        self.cache_mut(node_id).update_started.insert(key);
    }

    fn cache_mut(&mut self, node_id: NodeId) -> &mut StoredNodeCache {
        Arc::make_mut(self.caches.entry(node_id).or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::{BonePose, Pose, RootMotionDelta};

    #[test]
    fn first_output_survives_overwrite_upgrade_and_snapshot() {
        let node = NodeId::default();
        let key = StateKey::Default;
        let temporary = StateKey::Temporary(uuid::Uuid::nil());
        let mut cache = NodeCaches::default();
        cache.set_output_data(node, key, "pose".into(), DataValue::F32(1.0));
        assert!(matches!(
            &cache.caches[&node].output_data,
            CachedOutputs::One(..)
        ));
        let snapshot = cache.clone();

        cache.set_output_data(node, key, "pose".into(), DataValue::F32(2.0));
        assert!(matches!(
            &cache.caches[&node].output_data,
            CachedOutputs::One(..)
        ));
        cache.set_output_data(node, temporary, "pose".into(), DataValue::F32(3.0));
        cache.set_output_data(node, key, "Pose".into(), DataValue::F32(4.0));
        assert!(matches!(
            &cache.caches[&node].output_data,
            CachedOutputs::Table(..)
        ));
        assert_eq!(
            cache.get_output_data_ref(node, key, "pose"),
            Some(&DataValue::F32(2.0))
        );
        assert_eq!(
            cache.get_output_data_ref(node, temporary, "pose"),
            Some(&DataValue::F32(3.0))
        );
        assert_eq!(
            cache.get_output_data_ref(node, key, "Pose"),
            Some(&DataValue::F32(4.0))
        );
        assert_eq!(
            snapshot.get_output_data_ref(node, key, "pose"),
            Some(&DataValue::F32(1.0))
        );
        assert!(
            snapshot
                .get_output_data_ref(node, temporary, "pose")
                .is_none()
        );

        cache.next_frame();
        assert!(cache.get_output_data_ref(node, key, "pose").is_none());
    }

    #[test]
    fn borrowed_pin_keys_distinguish_states_and_pins() {
        let node = NodeId::default();
        let key = StateKey::Temporary(uuid::Uuid::nil());
        let mut caches = NodeCaches::default();
        caches.set_output_data(node, key, "pose".into(), DataValue::F32(2.0));
        caches.set_input_time_update(node, key, "pose".into(), TimeUpdate::Delta(0.25));

        assert_eq!(
            caches.get_output_data_ref(node, key, "pose"),
            Some(&DataValue::F32(2.0))
        );
        assert!(caches.get_output_data_ref(node, key, "phase").is_none());
        assert!(caches.get_output_data_ref(node, StateKey::Default, "pose").is_none());
        assert!(matches!(
            caches.get_input_time_update_by_pin(node, key, "pose"),
            Ok(TimeUpdate::Delta(0.25))
        ));
        assert!(matches!(
            caches.get_input_time_update_by_pin(node, key, "phase"),
            Err(GraphError::TimeUpdateMissingBack(TargetPin::NodeTime(id, pin)))
                if id == node && pin == "phase"
        ));
    }

    #[test]
    fn cached_pose_aliases_and_snapshots_isolate_changes() {
        let node = NodeId::default();
        let key = StateKey::Default;
        let pin = "pose".to_owned();
        let mut pose = Pose {
            root_motion: Some(RootMotionDelta {
                translation: bevy::math::Vec3::X,
                ..Default::default()
            }),
            ..Default::default()
        };
        pose.add_bone(BonePose::default(), Default::default());
        let mut caches = NodeCaches::default();
        caches.set_output_data(node, key, pin.clone(), pose.into());
        let alias = caches.get_cached_output(node, key, &pin).unwrap().clone();
        caches.set_cached_output(node, key, "Pose".into(), alias);
        let bone_storage = |cache: &NodeCaches, pin| {
            cache
                .get_output_data_ref(node, key, pin)
                .unwrap()
                .as_pose()
                .unwrap()
                .bones
                .as_ptr()
        };
        assert_eq!(
            bone_storage(&caches, "Pose"),
            bone_storage(&caches, &pin),
        );
        let mut writer = caches
            .get_output_data(node, key, pin.clone())
            .unwrap()
            .into_pose()
            .unwrap();
        writer.bones[0].translation = Some(bevy::math::Vec3::ONE);
        writer.root_motion.as_mut().unwrap().translation = bevy::math::Vec3::Y;
        let aliased_pose = caches
            .get_output_data_ref(node, key, "Pose")
            .unwrap()
            .as_pose()
            .unwrap();
        assert_eq!(aliased_pose.bones[0].translation, None);
        assert_eq!(
            aliased_pose.root_motion.as_ref().unwrap().translation,
            bevy::math::Vec3::X,
        );
        let mut snapshot = caches.clone();
        let pose_values = |caches: &NodeCaches| bone_storage(caches, &pin);
        assert_eq!(
            pose_values(&snapshot),
            pose_values(&caches),
            "snapshot copied unread pose"
        );
        snapshot.set_duration(node, key, Some(2.0));
        assert_eq!(pose_values(&snapshot), pose_values(&caches));
        assert!(caches.get_duration(node, key).is_err());
        assert_eq!(snapshot.get_duration(node, key).unwrap(), Some(2.0));
        snapshot.set_output_data(
            node,
            key,
            pin.clone(),
            Pose {
                timestamp: 3.0,
                ..Default::default()
            }
            .into(),
        );
        assert_ne!(pose_values(&snapshot), pose_values(&caches));
        assert_eq!(
            snapshot
                .get_output_data(node, key, pin.clone())
                .unwrap()
                .into_pose()
                .unwrap()
                .timestamp,
            3.0
        );
        assert_eq!(
            caches
                .get_output_data(node, key, pin)
                .unwrap()
                .into_pose()
                .unwrap()
                .timestamp,
            0.0
        );
        caches.next_frame();
        assert_eq!(snapshot.get_duration(node, key).unwrap(), Some(2.0));
    }
}
