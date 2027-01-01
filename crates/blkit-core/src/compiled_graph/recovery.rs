use super::*;
use std::collections::HashSet;

impl<D: GraphData> GraphDefinition<D> {
    fn node_kind(&self, name: &str) -> Result<&GraphNodeKind<D>, String> {
        self.nodes
            .iter()
            .find(|node| node.name == name)
            .map(|node| &node.kind)
            .ok_or_else(|| format!("unknown node {name}"))
    }

    // A selected index is meaningful only inside its split generation.
    // Do not cross the matching join when walking a still-open branch.
    fn on_route(&self, route: Option<&Route>, target: &str) -> Result<bool, String> {
        let first = if let Some(route) = route {
            self.branch(&route.split, route.index)?.target
        } else {
            self.nodes
                .iter()
                .find(|node| matches!(node.kind, GraphNodeKind::Start))
                .ok_or("missing start")?
                .name
        };
        let mut pending = vec![first];
        let mut visited = HashSet::new();
        while let Some(name) = pending.pop() {
            if !visited.insert(name) {
                continue;
            }
            if name == target {
                return Ok(true);
            }
            // A nested split can only have closed along this path by
            // passing its own join. Its open branches need another Route.
            if matches!(self.node_kind(name)?, GraphNodeKind::Split(_)) {
                pending.extend(self.nodes.iter().filter_map(|node| match node.kind {
                    GraphNodeKind::Join { split, .. } if split == name => Some(node.name),
                    _ => None,
                }));
                continue;
            }
            if matches!(self.node_kind(name)?, GraphNodeKind::Join { split, .. }
                if route.is_some_and(|r| r.split == *split))
            {
                continue;
            }
            pending.extend(
                self.links
                    .iter()
                    .enumerate()
                    .filter(|(i, edge)| {
                        edge.source == name
                            && self.boundary(*i).is_none_or(|event| event.interrupting)
                    })
                    .map(|(_, edge)| edge.target),
            );
        }
        Ok(false)
    }

    pub(super) fn saved_role(&self, node: &str, role: &Role<D::Value>) -> Result<(), String> {
        use GraphNodeKind as Kind;
        match (role, self.node_kind(node)?) {
            (Role::BoundaryEntry { link }, _)
                if self.boundary(*link).is_some()
                    && self
                        .links
                        .get(*link)
                        .is_some_and(|edge| edge.target == node) =>
            {
                Ok(())
            }
            (Role::Ai(_), Kind::Ai(_))
            | (Role::Http(_), Kind::Http(_))
            | (Role::Task, Kind::Task(_) | Kind::TaskWithCancel(..) | Kind::AsyncTask(_))
            | (Role::Batch(_), Kind::MultiInstance { .. } | Kind::AsyncMultiInstance { .. })
            | (Role::Request, Kind::InputRequest { .. })
            | (Role::Timer, Kind::PauseUntil(_) | Kind::PauseFor(_)) => Ok(()),
            (
                Role::NewChild { entered_at_ms } | Role::RunningChild { entered_at_ms },
                Kind::Subprocess { .. },
            ) if *entered_at_ms > 0 => Ok(()),
            (
                Role::Loop {
                    iterations,
                    started_at_ms,
                },
                Kind::TaskLoop(_, policy) | Kind::AsyncTaskLoop(_, policy),
            ) if *started_at_ms > 0
                && policy
                    .max_iterations
                    .is_none_or(|limit| *iterations < limit) =>
            {
                Ok(())
            }
            (
                Role::Continuation,
                Kind::Split(_)
                | Kind::Join { .. }
                | Kind::MultiInstance { .. }
                | Kind::AsyncMultiInstance { .. },
            ) if self.links.iter().any(|edge| edge.source == node) => Ok(()),
            (Role::Continuation, Kind::TaskLoop(_, policy) | Kind::AsyncTaskLoop(_, policy))
                if policy.before
                    && policy.initial.is_some()
                    && self.links.iter().any(|edge| edge.source == node) =>
            {
                Ok(())
            }
            _ => Err(format!("invalid saved role for {node}")),
        }
    }

    pub(super) fn restore_activations(
        &self,
        live: &mut LiveState<D>,
        definitions: &Definitions<D>,
    ) -> Result<(), String> {
        let state = &mut live.inner;
        let mut ids = HashSet::new();
        if state.next_activation_id == 0 || state.next_activation_id > i64::MAX as u64 {
            return Err("invalid next activation ID".into());
        }
        let claim = |ids: &mut HashSet<u64>, id| {
            if id == 0 || id >= state.next_activation_id || !ids.insert(id) {
                Err(format!("invalid or duplicate activation ID {id}"))
            } else {
                Ok(())
            }
        };
        let valid_field = |name: &str, batch| self.valid_field(name, batch);
        D::restore_fields(&mut state.completed, &valid_field)?;
        for (key, selected) in &state.selected {
            let (split, generation) = parse_generation(key)?;
            claim(&mut ids, generation)?;
            self.validate_selection(key, split, selected)?;
        }
        let mut observed = HashMap::new();
        let check_path =
            |path: &[Route], target: &str, id: u64, observed: &mut HashMap<(u64, usize), u64>| {
                let side = path
                    .first()
                    .is_some_and(|r| self.boundary(r.index).is_some_and(|e| !e.interrupting));
                if !side && !self.on_route(None, path.first().map_or(target, |r| &r.split))? {
                    return Err("missing split ancestry".to_string());
                }
                for (position, route) in path.iter().enumerate() {
                    let (next, upper) = path
                        .get(position + 1)
                        .map_or((target, id), |next| (next.split.as_str(), next.generation));
                    if route.generation >= upper
                        || !(side
                            && position == 0
                            && state
                                .boundaries
                                .as_ref()
                                .is_some_and(|events| events.sides.contains_key(&route.generation)))
                            && !state
                                .selected
                                .get(&format!("{}#{}", route.split, route.generation))
                                .is_some_and(|selected| selected.contains(&route.index))
                        || !self.on_route(Some(route), next)?
                    {
                        return Err("invalid branch path".to_string());
                    }
                    // Descendants may share the next split, but a single
                    // selected branch cannot own two different activations.
                    if observed
                        .insert((route.generation, route.index), upper)
                        .is_some_and(|old| old != upper)
                    {
                        return Err("duplicate branch owner".to_string());
                    }
                }
                Ok(())
            };
        let mut active_items = HashMap::new();
        let mut request_ids = HashSet::new();
        let mut running_children = HashSet::new();
        let active = state
            .ready
            .iter_mut()
            .map(|token| (token, Location::Ready))
            .chain(
                state
                    .pending
                    .iter_mut()
                    .map(|token| (token, Location::Pending)),
            )
            .chain(
                state
                    .waiting
                    .iter_mut()
                    .map(|wait| (&mut wait.token, Location::Waiting)),
            );
        for (token, location) in active {
            let context = |e: String| format!("activation {} ({}): {e}", token.id, token.node);
            claim(&mut ids, token.id).map_err(context)?;
            // The batch owns its path. Its individual items are checked
            // against that same path below.
            if !matches!(token.role, Role::Batch(_)) {
                check_path(&token.path, &token.node, token.id, &mut observed).map_err(context)?;
            }
            if !self
                .links
                .iter()
                .any(|link| link.source == token.incoming && link.target == token.node)
            {
                return Err(context("incoming link targets a different node".into()));
            }
            self.saved_role(&token.node, &token.role).map_err(context)?;
            let initial = matches!(token.role, Role::Loop { iterations: 0, .. })
                && matches!(self.node_kind(&token.node)?, GraphNodeKind::TaskLoop(_,p) | GraphNodeKind::AsyncTaskLoop(_,p) if p.before);
            D::restore_fields(&mut token.values, &|name, batch| {
                valid_field(name, batch)
                    && (D::has_field(&state.completed, name, batch)
                        || (initial && name == token.node))
            })
            .map_err(context)?;
            let require = |node: &str| {
                let batch = valid_field(node, true);
                if (batch || valid_field(node, false)) && !D::has_field(&token.values, node, batch)
                {
                    return Err(context(format!("missing route value for {node}")));
                }
                Ok(())
            };
            if matches!(token.role, Role::Continuation | Role::Loop { .. })
                && !matches!(token.role, Role::Loop { iterations: 0, .. } if !initial)
            {
                require(&token.node)?;
            }
            // A completed join discards branch-local fields. A handled
            // exceptional child likewise does not supply a normal output.
            if !self.events().iter().any(|e| {
                self.links
                    .get(e.link)
                    .is_some_and(|l| l.source == token.incoming && l.target == token.node)
            }) && !matches!(self.node_kind(&token.node)?, GraphNodeKind::Join { .. })
                && !(matches!(
                    self.node_kind(&token.incoming)?,
                    GraphNodeKind::Subprocess { .. }
                ) && self.links.iter().any(|edge| {
                    edge.source == token.incoming
                        && edge.target == token.node
                        && edge.label.is_some()
                }))
            {
                require(&token.incoming)?;
            }
            match (&mut token.role, location) {
                (Role::BoundaryEntry { link }, Location::Pending)
                    if self.links[*link].source == token.incoming =>
                {
                    continue;
                }
                (Role::Timer, Location::Waiting) | (Role::Continuation, Location::Pending) => {
                    continue;
                }
                (Role::Timer | Role::Continuation | Role::BoundaryEntry { .. }, _)
                | (_, Location::Waiting | Location::Pending) => {
                    return Err(context("activation in wrong queue".into()));
                }
                (Role::Batch(item), Location::Ready) => {
                    D::restore_value(Payload::Item(&token.node), &mut item.input)
                        .map_err(context)?;
                    let batch = state
                        .multi
                        .get(&item.batch_id)
                        .ok_or_else(|| context("unknown batch".into()))?;
                    if batch.node != token.node
                        || batch.path != token.path
                        || item.batch_id >= token.id
                        || !matches!(batch.results.get(item.item_index), Some(None))
                        || active_items
                            .insert((item.batch_id, item.item_index), token.id)
                            .is_some()
                        || !batch
                            .items
                            .get(item.item_index)
                            .is_some_and(|value| same_value(value, &item.input))
                    {
                        return Err(context("invalid batch reference".into()));
                    }
                }
                (Role::Request, Location::Ready) => {
                    let request = state
                        .requests
                        .get(&token.id)
                        .ok_or_else(|| context("missing request".into()))?;
                    if !matches!(self.node_kind(&token.node)?, GraphNodeKind::InputRequest { prompt, schema, .. } if *prompt == request.prompt && *schema == request.schema)
                    {
                        return Err(context("request prompt or schema mismatch".into()));
                    }
                    request_ids.insert(token.id);
                }
                (Role::RunningChild { entered_at_ms }, Location::Ready) => {
                    if !state
                        .children
                        .get(&token.id)
                        .is_some_and(|child| child.entered_at_ms == *entered_at_ms)
                    {
                        return Err(context("missing or mismatched child".into()));
                    }
                    running_children.insert(token.id);
                }
                _ => {}
            }
        }
        if request_ids.len() != state.requests.len() {
            return Err("orphan outstanding request".into());
        }
        for (&id, (node, value)) in &mut state.history {
            claim(&mut ids, id)?;
            if !valid_field(node, false) && !valid_field(node, true)
                || matches!(self.node_kind(node)?, GraphNodeKind::Join { .. })
            {
                return Err(format!("invalid history producer {node}"));
            }
            D::restore_value(Payload::Output(node), value)
                .map_err(|e| format!("committed activation {id} ({node}): {e}"))?;
        }
        for (join, parts) in &mut state.route_progress {
            self.restore_join(join, parts, &state.selected, &mut observed)?;
        }
        for (&id, batch) in &mut state.multi {
            claim(&mut ids, id)?;
            check_path(&batch.path, &batch.node, id, &mut observed)?;
            self.restore_batch(id, batch, &state.history, &mut active_items)?;
        }
        for (key, selected) in &state.selected {
            let (_, generation) = parse_generation(key)?;
            if !selected
                .iter()
                .all(|index| observed.contains_key(&(generation, *index)))
            {
                return Err(format!("unaccounted branch for {key}"));
            }
        }
        self.restore_events(state, &mut ids, &observed)?;
        self.restore_children(state, definitions, &running_children)?;
        self.restore_finish(state, definitions)
    }

    fn restore_finish(
        &self,
        state: &mut Checkpoint<D::Value, D::Fields>,
        definitions: &Definitions<D>,
    ) -> Result<(), String> {
        if let Some(finish) = &mut state.finish {
            if !state.ready.is_empty()
                || !state.pending.is_empty()
                || !state.waiting.is_empty()
                || !state.selected.is_empty()
            {
                return Err("terminal checkpoint contains active work".into());
            }
            match finish {
                Ok(value) => {
                    if !self
                        .nodes
                        .iter()
                        .any(|node| matches!(node.kind, GraphNodeKind::End))
                    {
                        return Err("missing process end".into());
                    }
                    D::restore_value(Payload::End(self.name), value)?;
                }
                Err(terminal) => {
                    if !self.recognizes_terminal(terminal, definitions, &mut HashSet::new()) {
                        return Err(format!("invalid terminal {terminal:?}"));
                    }
                }
            }
        } else if state.ready.is_empty() && state.waiting.is_empty() && state.pending.is_empty() {
            return Err("checkpoint has no remaining work or result".into());
        }
        Ok(())
    }

    pub(super) fn valid_field(&self, name: &str, batch: bool) -> bool {
        self.node_kind(name).is_ok_and(|kind| match kind {
            GraphNodeKind::MultiInstance { .. } | GraphNodeKind::AsyncMultiInstance { .. } => batch,
            GraphNodeKind::Ai(_)
            | GraphNodeKind::Http(_)
            | GraphNodeKind::Task(_)
            | GraphNodeKind::AsyncTask(_)
            | GraphNodeKind::TaskLoop(..)
            | GraphNodeKind::AsyncTaskLoop(..)
            | GraphNodeKind::TaskWithCancel(..)
            | GraphNodeKind::Join { .. }
            | GraphNodeKind::Subprocess { .. }
            | GraphNodeKind::InputRequest { .. } => !batch,
            _ => false,
        })
    }

    fn validate_selection(&self, key: &str, split: &str, selected: &[usize]) -> Result<(), String> {
        let GraphNodeKind::Split(kind) = self.node_kind(split)? else {
            return Err(format!("unknown split {key}"));
        };
        if selected.is_empty() || !selected.windows(2).all(|pair| pair[0] < pair[1]) {
            return Err(format!("invalid selection for split {key}"));
        }
        let mut fallback = false;
        for &index in selected {
            fallback |= self.branch(split, index)?.fallback;
        }
        let valid = match *kind {
            "and" => self
                .links
                .iter()
                .enumerate()
                .filter_map(|(i, link)| (link.source == split).then_some(i))
                .eq(selected.iter().copied()),
            "or" => !fallback || selected.len() == 1,
            "xor" => selected.len() == 1,
            _ => false,
        };
        if !valid {
            return Err(format!("invalid selection for split {key}"));
        }
        Ok(())
    }

    fn restore_join(
        &self,
        join: &str,
        parts: &mut [JoinPart<D::Value, D::Fields>],
        choices: &HashMap<String, Vec<usize>>,
        observed: &mut HashMap<(u64, usize), u64>,
    ) -> Result<(), String> {
        let valid_field = |name: &str, batch| self.valid_field(name, batch);
        let (name, generation) = parse_generation(join)?;
        let GraphNodeKind::Join { split, .. } = self.node_kind(name)? else {
            return Err(format!("unknown join {join}"));
        };
        let selected = choices
            .get(&format!("{split}#{generation}"))
            .ok_or("missing split generation")?;
        if parts.is_empty() || parts.len() >= selected.len() {
            return Err("invalid partial join size".into());
        }
        let mut seen = HashSet::new();
        for part in parts {
            let route = &part.route;
            if route.split != *split
                || route.generation != generation
                || !selected.contains(&route.index)
                || !seen.insert(route.index)
                || !self.on_route(Some(route), name)?
            {
                return Err(format!("unexpected branch {} at join {join}", route.index));
            }
            if observed
                .insert((generation, route.index), generation)
                .is_some()
            {
                return Err(format!(
                    "branch {} already accounted for at join {join}",
                    route.index
                ));
            }
            let label = self.branch(split, route.index)?.label;
            D::restore_value(Payload::Branch(name, label), &mut part.value)
                .map_err(|e| format!("join {join}: {e}"))?;
            D::restore_fields(&mut part.fields, &valid_field)?;
        }
        Ok(())
    }

    fn restore_batch(
        &self,
        id: u64,
        batch: &mut MultiProgress<D::Value, D::Fields>,
        history: &HashMap<u64, (String, D::Value)>,
        active_items: &mut HashMap<(u64, usize), u64>,
    ) -> Result<(), String> {
        let valid_field = |name: &str, batch| self.valid_field(name, batch);
        if !matches!(self.node_kind(&batch.node)?, GraphNodeKind::MultiInstance { parallel, .. } | GraphNodeKind::AsyncMultiInstance { parallel, .. } if *parallel == batch.parallel)
            || batch.items.is_empty()
            || batch.items.len() != batch.results.len()
        {
            return Err(format!("batch {id}: invalid owner or count"));
        }

        D::restore_fields(&mut batch.values, &valid_field)?;
        let mut pending = false;
        let mut previous = id;
        for (index, (input, result)) in batch.items.iter_mut().zip(&mut batch.results).enumerate() {
            D::restore_value(Payload::Item(&batch.node), input)
                .map_err(|e| format!("batch {id}: {e}"))?;
            let active = active_items.remove(&(id, index));
            // Parallel items are allocated together, in order. Sequential
            // items can have intervening activations from other branches.
            if let Some(activation) = active.or_else(|| result.as_ref().map(|slot| slot.activation))
            {
                if activation <= previous || (batch.parallel && activation != previous + 1) {
                    return Err(format!("batch {id}: invalid activation for item {index}"));
                }
                previous = activation;
            }
            if let Some(slot) = result {
                D::restore_value(Payload::Output(&batch.node), &mut slot.value)
                    .map_err(|e| format!("batch {id}: {e}"))?;
                if active.is_some()
                    || slot.index != index
                    || slot.batch != id
                    || (!batch.parallel && pending)
                    || !history
                        .get(&slot.activation)
                        .is_some_and(|(node, v)| *node == batch.node && same_value(v, &slot.value))
                {
                    return Err(format!("batch {id}: invalid committed slot {index}"));
                }
            } else {
                if active.is_some() != (batch.parallel || !pending) {
                    return Err(format!("batch {id}: unaccounted item {index}"));
                }
                pending = true;
            }
        }
        if !pending {
            return Err(format!("batch {id}: already complete"));
        }
        Ok(())
    }

    fn restore_children(
        &self,
        state: &mut Checkpoint<D::Value, D::Fields>,
        definitions: &Definitions<D>,
        running_children: &HashSet<u64>,
    ) -> Result<(), String> {
        for (&id, child) in &mut state.children {
            let context = |e: String| format!("child activation {id} ({}): {e}", child.process);
            if !running_children.contains(&id) {
                return Err(context("expected running subprocess".into()));
            }
            let token = state
                .ready
                .iter()
                .find(|token| token.id == id)
                .ok_or("missing parent token")?;
            if !matches!(self.node_kind(&token.node)?, GraphNodeKind::Subprocess { process, .. } if *process == child.process)
            {
                return Err(context("compiled process mismatch".into()));
            }
            let mut child_path = state.owner.clone();
            child_path.push((self.name.to_owned(), id));
            if child.checkpoint.owner != child_path || child.attempt == 0 {
                return Err(context("invalid child owner or attempt".into()));
            }
            let graph = definitions
                .get(&(
                    self.namespace.into(),
                    self.version.into(),
                    child.process.clone(),
                ))
                .ok_or_else(|| context("missing compiled subprocess".into()))?;
            let claimed = child
                .first_claimed_at_ms
                .ok_or_else(|| context("missing first claim".into()))?;
            let attempt_ok = match (
                &graph.retry,
                child.first_failure_at_ms,
                child.next_eligible_at_ms,
            ) {
                (_, None, None) => child.attempt == 1,
                (Some(policy), Some(_), None) => {
                    child.attempt > 1 && child.attempt - 1 <= policy.max_retries
                }
                (Some(policy), Some(first), Some(wake)) => {
                    child.attempt <= policy.max_retries
                        && wake >= first
                        && u128::from(wake.abs_diff(first)) <= policy.retry_for.as_millis()
                }
                _ => false,
            };
            if !attempt_ok {
                return Err(context("child retry does not match compiled policy".into()));
            }
            if child.deadline_at_ms != graph.child_deadline(child.entered_at_ms, claimed)? {
                return Err(context(
                    "child deadline does not match compiled policy".into(),
                ));
            }
            graph
                .check_identity(&child.checkpoint)
                .and_then(|()| D::restore_value(Payload::Start(&child.process), &mut child.input))
                .and_then(|()| graph.restore_activations(&mut child.checkpoint, definitions))
                .map_err(context)?;
        }
        Ok(())
    }

    fn recognizes_terminal(
        &self,
        terminal: &GraphTerminal,
        definitions: &Definitions<D>,
        visited: &mut HashSet<&'static str>,
    ) -> bool {
        if !visited.insert(self.name) {
            return false;
        }
        if let GraphTerminal::Error(name) = terminal {
            if name == "timeout" && self.deadline.is_some() {
                return true;
            }
            if name == "task-iteration-limit"
                && self.nodes.iter().any(|node| {
                    matches!(
                        node.kind,
                        GraphNodeKind::TaskLoop(..) | GraphNodeKind::AsyncTaskLoop(..)
                    )
                })
            {
                return true;
            }
        }
        self.nodes.iter().any(|node| match (&node.kind, terminal) {
            (GraphNodeKind::Error, GraphTerminal::Error(name))
            | (GraphNodeKind::Cancel, GraphTerminal::Cancel(name))
            | (GraphNodeKind::Terminate, GraphTerminal::Terminate(name)) => node.name == name,
            (GraphNodeKind::Subprocess { process, .. }, _) => definitions
                .get(&(
                    self.namespace.into(),
                    self.version.into(),
                    (*process).into(),
                ))
                .is_some_and(|child| child.recognizes_terminal(terminal, definitions, visited)),
            _ => false,
        })
    }
}

enum Location {
    Ready,
    Pending,
    Waiting,
}

fn parse_generation(key: &str) -> Result<(&str, u64), String> {
    let (name, part) = key.split_once('#').ok_or("missing generation")?;
    let id = part.parse::<u64>().map_err(|_| "invalid generation")?;
    if id == 0 || id.to_string() != part {
        return Err("invalid generation".into());
    }
    Ok((name, id))
}

fn same_value<V: Serialize>(left: &V, right: &V) -> bool {
    matches!((serde_json::to_value(left), serde_json::to_value(right)), (Ok(a), Ok(b)) if a == b)
}
