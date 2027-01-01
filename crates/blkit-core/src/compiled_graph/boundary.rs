use super::*;

pub struct Boundary<D: GraphData> {
    pub link: usize,
    pub name: &'static str,
    pub interrupting: bool,
    pub trigger: Trigger<D>,
}

pub type Condition<D> = for<'a> fn(
    &<D as GraphData>::Value,
    &<D as GraphData>::Fields,
    &dyn Fn(&str) -> Option<&'a <D as GraphData>::Fields>,
) -> Result<Option<bool>, String>;

pub enum Trigger<D: GraphData> {
    Condition {
        /// Producer and the common split whose generation owns the value.
        watched: &'static [(&'static str, &'static str)],
        evaluate: Condition<D>,
    },
    Timer(i64),
    Error(fn(&str, &str, Option<u16>) -> Result<bool, String>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Subscription {
    link: usize,
    name: String,
    due: Option<i64>,
    previous: Option<bool>,
    firings: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Visit<F> {
    // Stable across loop iterations, unlike the current work ticket.
    identity: u64,
    host: String,
    entered: i64,
    path: Vec<Route>,
    values: F,
    subscriptions: Vec<Subscription>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BranchOwner {
    visit: u64,
    link: usize,
    firing: u64,
}

// A present result can itself serialize to JSON null.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending<V> {
    result: V,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    deny_unknown_fields,
    bound(deserialize = "V: Deserialize<'de>, F: Deserialize<'de> + Default")
)]
pub(super) struct Events<V, F> {
    visits: BTreeMap<u64, Visit<F>>,
    observed: BTreeMap<u64, BTreeMap<String, F>>,
    pub(super) sides: BTreeMap<u64, BranchOwner>,
    pending: Option<Pending<V>>,
    // Retain the identities and reservations, never dispatch these again.
    closed: Vec<Activation<V, F>>,
    // A worker reloads these IDs from the store before consuming replies.
    #[serde(skip)]
    answered: std::collections::BTreeSet<u64>,
}

impl<V, F> Events<V, F> {
    pub(super) fn new() -> Self {
        Self {
            visits: BTreeMap::new(),
            observed: BTreeMap::new(),
            sides: BTreeMap::new(),
            pending: None,
            closed: vec![],
            answered: Default::default(),
        }
    }
    pub(super) fn hold(&mut self, result: V) {
        self.pending = Some(Pending { result });
    }

    pub(super) fn wake(&self) -> Option<i64> {
        self.visits
            .values()
            .flat_map(|v| &v.subscriptions)
            .filter(|s| s.firings == 0)
            .filter_map(|s| s.due)
            .min()
    }
    pub(super) fn close(&mut self, id: u64) {
        self.answered.remove(&id);
        self.visits.remove(&id);
    }
    pub(super) fn repeat(&mut self, old: u64, new: u64) {
        if let Some(visit) = self.visits.remove(&old) {
            self.visits.insert(new, visit);
        }
    }
    pub(super) fn joined(&mut self, generation: u64) {
        self.observed.remove(&generation);
    }
    pub(super) fn clear(&mut self) {
        self.answered.clear();
        self.visits.clear();
        self.observed.clear();
        self.sides.clear();
        self.pending = None;
    }
}

fn generation(path: &[Route], split: &str) -> Option<u64> {
    path.iter()
        .rev()
        .find(|r| r.split == split)
        .map(|r| r.generation)
}

impl<D: GraphData> GraphDefinition<D> {
    pub(super) fn events(&self) -> &'static [Boundary<D>] {
        D::boundaries(self.name)
    }
    pub(super) fn boundary(&self, index: usize) -> Option<&'static Boundary<D>> {
        self.events().iter().find(|event| event.link == index)
    }

    fn subscriptions(&self, host: &str, entered: i64) -> Result<Vec<Subscription>, String> {
        let mut items = vec![];
        for event in self.events() {
            let link = self.links.get(event.link).ok_or("unknown boundary edge")?;
            if link.source != host {
                continue;
            }
            let due = match event.trigger {
                Trigger::Timer(ms) if ms > 0 => {
                    Some(entered.checked_add(ms).ok_or("boundary due overflow")?)
                }
                Trigger::Timer(_) => return Err("invalid boundary duration".into()),
                Trigger::Error(_) if !event.interrupting => {
                    return Err("boundary errors must be interrupting".into());
                }
                _ => None,
            };
            items.push(Subscription {
                link: event.link,
                name: event.name.into(),
                due,
                previous: None,
                firings: 0,
            });
        }
        items.sort_by_key(|s| s.link);
        Ok(items)
    }

    pub(super) fn arm(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        host: &str,
        path: &[Route],
        values: &D::Fields,
        budget: &mut usize,
    ) -> Result<bool, String> {
        if self.events().is_empty() {
            return Ok(false);
        }
        let entered = state.now();
        let subscriptions = self.subscriptions(host, entered)?;
        if subscriptions.is_empty() {
            return Ok(false);
        }
        // Reserve an identity before evaluating entry predicates. Additional
        // branches can allocate other IDs before the host itself is entered.
        let id = state.inner.next_activation_id;
        state.inner.next_activation_id += 1;
        let mut fields = values.clone();
        D::clear(&mut fields, host);
        state.inner.boundaries.as_mut().unwrap().visits.insert(
            id,
            Visit {
                identity: id,
                host: host.into(),
                entered,
                path: path.to_vec(),
                values: fields,
                subscriptions,
            },
        );
        self.conditions(input, state, id, None, budget)?;
        let next = state.next_activation_id;
        let events = state.inner.boundaries.as_mut().unwrap();
        if !events.visits.contains_key(&id) {
            return Ok(true);
        }
        events.repeat(id, next);
        Ok(false)
    }

    fn conditions(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        id: u64,
        change: Option<(&str, u64)>,
        budget: &mut usize,
    ) -> Result<(), String> {
        let Some(visit) = state
            .boundaries
            .as_ref()
            .filter(|b| !b.answered.contains(&id))
            .and_then(|b| b.visits.get(&id))
        else {
            return Ok(());
        };
        let links: Vec<_> = visit.subscriptions.iter().map(|s| s.link).collect();
        for index in links {
            let event = self.boundary(index).ok_or("invalid subscription")?;
            let Trigger::Condition { watched, evaluate } = event.trigger else {
                continue;
            };
            let events = state.inner.boundaries.as_mut().unwrap();
            let Some(visit) = events.visits.get_mut(&id) else {
                break;
            };
            if let Some((producer, gen_id)) = change
                && !watched.iter().any(|(node, split)| {
                    *node == producer && generation(&visit.path, split) == Some(gen_id)
                })
            {
                continue;
            }
            let read = |node: &str| {
                let split = watched.iter().find(|(n, _)| *n == node)?.1;
                events
                    .observed
                    .get(&generation(&visit.path, split)?)?
                    .get(node)
            };
            let Some(result) = evaluate(input, &visit.values, &read)? else {
                continue;
            };
            let sub = visit
                .subscriptions
                .iter_mut()
                .find(|s| s.link == index)
                .unwrap();
            if sub.previous.replace(result) != Some(true) && result {
                self.fire(input, state, id, event, budget)?;
            }
        }
        Ok(())
    }

    pub(super) fn publish(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        source: &str,
        path: &[Route],
        value: &D::Value,
    ) -> Result<(), String> {
        if state.boundaries.is_none() {
            return Ok(());
        }
        for route in path {
            if state.finish.is_some()
                || !self.events().iter().any(|event| {
                    matches!(event.trigger, Trigger::Condition { watched, .. }
                    if watched.contains(&(source,route.split.as_str())))
                })
            {
                continue;
            }
            let events = state.inner.boundaries.as_mut().unwrap();
            let fields = events
                .observed
                .entry(route.generation)
                .or_default()
                .entry(source.into())
                .or_default();
            D::put(fields, source, value.clone())?;
            let ids: Vec<_> = events.visits.keys().copied().collect();
            for id in ids {
                self.conditions(input, state, id, Some((source, route.generation)), &mut 64)?;
            }
        }
        Ok(())
    }

    pub(super) fn fire_due(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        now: i64,
    ) -> Result<(), String> {
        let Some(events) = &state.boundaries else {
            return Ok(());
        };
        let mut due = vec![];
        for (&id, visit) in &events.visits {
            if events.answered.contains(&id) {
                continue;
            }
            for sub in &visit.subscriptions {
                if let Some(at) = sub.due
                    && at <= now
                    && sub.firings == 0
                {
                    due.push((at, sub.link, id));
                }
            }
        }
        due.sort_unstable();
        for (_, index, id) in due {
            self.fire(
                input,
                state,
                id,
                self.boundary(index).ok_or("unknown timer")?,
                &mut 64,
            )?;
        }
        Ok(())
    }

    fn fire(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        id: u64,
        event: &Boundary<D>,
        budget: &mut usize,
    ) -> Result<(), String> {
        let events = state.inner.boundaries.as_mut().unwrap();
        let Some(visit) = events.visits.get_mut(&id) else {
            return Ok(());
        };
        let sub = visit
            .subscriptions
            .iter_mut()
            .find(|s| s.link == event.link)
            .ok_or("missing boundary")?;
        sub.firings = sub
            .firings
            .checked_add(1)
            .ok_or("boundary firing overflow")?;
        let values = visit.values.clone();
        let path = if event.interrupting {
            let path = visit.path.clone();
            events.close(id);
            state.inner.requests.remove(&id);
            if let Some(index) = state.inner.ready.iter().position(|t| t.id == id) {
                let token = state.inner.ready.remove(index);
                if matches!(
                    token.role,
                    Role::Request
                        | Role::Http(http::Phase::Active(_))
                        | Role::Ai(ai::Phase::Reserved(_))
                ) {
                    events.closed.push(token);
                }
            }
            state.inner.children.remove(&id);
            state.inner.waiting.retain(|wait| wait.token.id != id);
            state.inner.multi.remove(&id);
            state
                .inner
                .ready
                .retain(|t| !matches!(&t.role,Role::Batch(item) if item.batch_id==id));
            path
        } else {
            let branch = state.inner.next_activation_id;
            state.inner.next_activation_id += 1;
            events.sides.insert(
                branch,
                BranchOwner {
                    visit: visit.identity,
                    link: event.link,
                    firing: sub.firings,
                },
            );
            vec![Route {
                split: visit.host.clone(),
                index: event.link,
                generation: branch,
            }]
        };
        if *budget == 0 {
            // Preserve the selected edge so a bounded cycle can yield without
            // re-evaluating the old visit or dispatching its original task.
            let edge = &self.links[event.link];
            let token = Self::activation(
                state,
                (edge.source, edge.target),
                Role::BoundaryEntry { link: event.link },
                path,
                values,
            );
            state.inner.pending.push(token);
            return Ok(());
        }
        *budget -= 1;
        self.enter(input, state, &self.links[event.link], path, values, budget)
    }

    pub(super) fn end_side(&self, state: &mut LiveState<D>, path: &[Route]) -> Result<(), String> {
        let [route] = path else {
            return Err("unjoined boundary branch".into());
        };
        let events = state
            .inner
            .boundaries
            .as_mut()
            .ok_or("unexpected boundary_end")?;
        let owner = events
            .sides
            .remove(&route.generation)
            .ok_or("unknown boundary firing")?;
        if owner.link != route.index {
            return Err("wrong boundary end".into());
        }
        if events.sides.is_empty()
            && let Some(Pending { result }) = events.pending.take()
        {
            state.inner.finish(Ok(result));
        }
        Ok(())
    }

    #[cfg(feature = "worker")]
    pub(super) fn error_link(
        &self,
        host: &str,
        outcome: &str,
        reason: &str,
        status: Option<u16>,
    ) -> Result<Option<&GraphLink<D>>, String> {
        for (index, link) in self
            .links
            .iter()
            .enumerate()
            .filter(|(_, l)| l.source == host)
        {
            if let Some(Boundary {
                trigger: Trigger::Error(matches),
                ..
            }) = self.boundary(index)
                && matches(outcome, reason, status)?
            {
                return Ok(Some(link));
            }
        }
        Ok(self
            .links
            .iter()
            .find(|l| l.source == host && l.label == Some(outcome)))
    }
}

impl<D: GraphData> GraphDefinition<D> {
    // Follow nested branches, stopping at the join that closes the observed generation.
    fn reaches_producer(&self, split: &str, index: usize, producer: &str) -> bool {
        let Ok(first) = self.branch(split, index) else {
            return false;
        };
        let mut pending = vec![first.target];
        let mut seen = std::collections::HashSet::new();
        while let Some(node) = pending.pop() {
            if !seen.insert(node)
                || self.nodes.iter().any(|n| {
                    n.name == node
                        && matches!(n.kind, GraphNodeKind::Join{split:owner,..} if owner==split)
                })
            {
                continue;
            }
            if node == producer {
                return true;
            }
            pending.extend(
                self.links
                    .iter()
                    .enumerate()
                    .filter(|(i, l)| {
                        l.source == node && self.boundary(*i).is_none_or(|e| e.interrupting)
                    })
                    .map(|(_, l)| l.target),
            );
        }
        false
    }

    pub(super) fn restore_events(
        &self,
        state: &mut Checkpoint<D::Value, D::Fields>,
        claimed: &mut std::collections::HashSet<u64>,
        observed: &HashMap<(u64, usize), u64>,
    ) -> Result<(), String> {
        let Some(events) = &mut state.boundaries else {
            return if self.events().is_empty() {
                Ok(())
            } else {
                Err("missing boundary checkpoint".into())
            };
        };
        if self.events().is_empty() {
            return Err("unexpected boundary state".into());
        }
        for token in &mut events.closed {
            if token.id == 0
                || token.id >= state.next_activation_id
                || !claimed.insert(token.id)
                || !matches!(
                    token.role,
                    Role::Request
                        | Role::Http(http::Phase::Active(_))
                        | Role::Ai(ai::Phase::Reserved(_))
                )
                || !self.events().iter().any(|e| {
                    e.interrupting
                        && !matches!(e.trigger, Trigger::Error(_))
                        && self
                            .links
                            .get(e.link)
                            .is_some_and(|link| link.source == token.node)
                })
                || !self
                    .links
                    .iter()
                    .any(|link| link.source == token.incoming && link.target == token.node)
            {
                return Err("invalid closed boundary activation".into());
            }
            self.saved_role(&token.node, &token.role)?;
            D::restore_fields(&mut token.values, &|name, batch| {
                self.valid_field(name, batch) && D::has_field(&state.completed, name, batch)
            })?;
        }
        let mut owners = HashMap::new();
        for t in state
            .ready
            .iter()
            .chain(state.waiting.iter().map(|w| &w.token))
        {
            if !matches!(t.role, Role::Batch(_)) {
                owners.insert(t.id, (&t.node, &t.path));
            }
        }
        for (&id, batch) in &state.multi {
            owners.insert(id, (&batch.node, &batch.path));
        }
        for (id, (host, path)) in owners {
            let expected = self.events().iter().any(|e| {
                self.links
                    .get(e.link)
                    .is_some_and(|link| link.source == host)
            });
            if expected != events.visits.contains_key(&id) {
                return Err(format!("missing or unexpected boundary visit {id}"));
            }
            if let Some(visit) = events.visits.get(&id)
                && (&visit.host != host || &visit.path != path)
            {
                return Err("boundary activation mismatch".into());
            }
        }
        for (&id, visit) in &mut events.visits {
            if visit.identity == 0 || visit.identity >= id || !claimed.insert(visit.identity) {
                return Err("invalid boundary visit identity".into());
            }
            if !state
                .ready
                .iter()
                .any(|t| t.id == id && !matches!(t.role, Role::Batch(_)))
                && !state.waiting.iter().any(|t| t.token.id == id)
                && !state.multi.contains_key(&id)
            {
                return Err("inactive boundary visit".into());
            }
            D::restore_fields(&mut visit.values, &|node, batch| {
                node != visit.host
                    && self.valid_field(node, batch)
                    && D::has_field(&state.completed, node, batch)
            })?;
            let expected = self.subscriptions(&visit.host, visit.entered)?;
            if expected.len() != visit.subscriptions.len() {
                return Err("invalid boundary count".into());
            }
            for (sub, want) in visit.subscriptions.iter().zip(expected) {
                let event = self.boundary(want.link).ok_or("missing boundary")?;
                if sub.name != want.name
                    || sub.link != want.link
                    || sub.due != want.due
                    || (event.interrupting && sub.firings != 0)
                    || sub.firings >= state.next_activation_id
                    || match event.trigger {
                        Trigger::Timer(_) => sub.firings > 1 || sub.previous.is_some(),
                        Trigger::Error(_) => sub.firings != 0 || sub.previous.is_some(),
                        Trigger::Condition { .. } => {
                            sub.previous == Some(true) && sub.firings == 0
                                || sub.previous.is_none() && sub.firings > 0
                        }
                    }
                {
                    return Err(format!("invalid boundary subscription {}", sub.name));
                }
            }
        }
        for (&id, fields) in &mut events.observed {
            for (producer, values) in fields {
                let watched = self.events().iter().any(|event| {
                    let Trigger::Condition { watched, .. } = event.trigger else {
                        return false;
                    };
                    watched.iter().any(|(source, split)| {
                        *source == producer
                            && state
                                .selected
                                .get(&format!("{split}#{id}"))
                                .is_some_and(|indices| {
                                    indices
                                        .iter()
                                        .any(|&index| self.reaches_producer(split, index, producer))
                                })
                    })
                });
                if !watched {
                    return Err("unexpected boundary observation".into());
                }
                let batch = self.valid_field(producer, true);
                D::restore_fields(values, &|node, is_batch| {
                    node == producer && batch == is_batch
                })?;
                if !D::has_field(values, producer, batch)
                    || !D::has_field(&state.completed, producer, batch)
                {
                    return Err("missing boundary observation".into());
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        for (&id, owner) in &events.sides {
            if let Some(visit) = events
                .visits
                .values()
                .find(|visit| visit.identity == owner.visit)
            {
                if !visit
                    .subscriptions
                    .iter()
                    .any(|sub| sub.link == owner.link && sub.firings >= owner.firing)
                {
                    return Err("boundary firing exceeds visit count".into());
                }
            } else if claimed.contains(&owner.visit) {
                return Err("wrong boundary firing owner".into());
            }
            if id >= state.next_activation_id
                || owner.visit == 0
                || owner.visit >= id
                || !claimed.insert(id)
                || owner.firing == 0
                || !seen.insert((owner.visit, owner.link, owner.firing))
                || !observed.contains_key(&(id, owner.link))
                || !self.boundary(owner.link).is_some_and(|e| {
                    !e.interrupting
                        && (!matches!(e.trigger, Trigger::Timer(_)) || owner.firing == 1)
                })
            {
                return Err("invalid boundary firing".into());
            }
        }
        let main_active = state
            .ready
            .iter()
            .chain(&state.pending)
            .chain(state.waiting.iter().map(|wait| &wait.token))
            .any(|token| {
                token
                    .path
                    .first()
                    .is_none_or(|route| !events.sides.contains_key(&route.generation))
            });
        let needs_result = !events.sides.is_empty() && !main_active && state.finish.is_none();
        if events.pending.is_some() != needs_result {
            return Err("inconsistent pending result".into());
        }
        if let Some(pending) = &mut events.pending {
            D::restore_value(Payload::End(self.name), &mut pending.result)?;
        }
        Ok(())
    }
}

#[cfg(any(feature = "local-persistence", feature = "remote-persistence"))]
impl GraphCheckpoint {
    pub(crate) fn interrupted_requests(&self) -> Vec<String> {
        let mut ids: Vec<_> = self
            .boundaries
            .iter()
            .flat_map(|b| {
                b.closed
                    .iter()
                    .filter(|token| matches!(token.role, Role::Request))
                    .map(|token| token.id.to_string())
            })
            .collect();
        for (child_id, child) in &self.children {
            ids.extend(
                child
                    .checkpoint
                    .interrupted_requests()
                    .iter()
                    .map(|id| format!("{child_id}/{id}")),
            );
        }
        ids
    }
}

#[cfg(feature = "worker")]
impl<V, F> Checkpoint<V, F> {
    pub(super) fn closed_activations(&self) -> impl Iterator<Item = &Activation<V, F>> {
        self.boundaries.iter().flat_map(|b| &b.closed)
    }
    pub(crate) fn mark_answered(&mut self, request: &str) {
        if let Some((scope, rest)) = request.split_once('/') {
            if let Ok(id) = scope.parse::<u64>()
                && let Some(child) = self.children.get_mut(&id)
            {
                child.checkpoint.inner.mark_answered(rest);
            }
        } else if let Ok(id) = request.parse::<u64>()
            && let Some(events) = &mut self.boundaries
            && events.visits.contains_key(&id)
        {
            events.answered.insert(id);
        }
    }

    pub(crate) fn has_boundaries(&self) -> bool {
        self.boundaries.is_some()
            || self
                .children
                .values()
                .any(|child| child.checkpoint.has_boundaries())
    }
    pub(crate) fn active_work(&self, path: &[u64], id: u64) -> bool {
        if let Some((first, rest)) = path.split_first() {
            return self
                .children
                .get(first)
                .is_some_and(|child| child.checkpoint.active_work(rest, id));
        }
        self.ready.iter().any(|token| token.id == id)
    }
}
