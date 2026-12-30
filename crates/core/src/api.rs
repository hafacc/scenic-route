//! The worker's requests and replies (web/src/routing/protocol.ts and dispatch.ts): each answer
//! prepares the departure's fields first, as the dispatch does, so a caller needs one call a request.

use crate::calendar::LocalClock;
use crate::cost::Weights;
use crate::router::Router;
use crate::search::{RouteResult, RouteStep};
use crate::snap::Snap;
use crate::waypoints::{MAX_WAYPOINTS, WaypointPlan};

/// A route request: one trip under one weight vector at one departure.
#[derive(Clone, Copy, Debug)]
pub struct RouteRequest {
    /// The departure.
    pub clock: LocalClock,
    /// The lens's weights and switches.
    pub weights: Weights,
    /// Where the trip starts.
    pub start: Snap,
    /// Where it ends.
    pub dest: Snap,
}

/// The answer to a route request or a drag frame.
#[derive(Clone, Debug)]
pub struct RouteReply {
    /// The route, or None when nothing finite reaches the destination.
    pub result: Option<RouteResult>,
    /// False when the path matches the previous answer's route; a drag frame is always changed.
    pub changed: bool,
    /// The shade field was (re)built for this answer.
    pub shade_rebuilt: bool,
    /// The shade bake failed, so this departure carries no sun or shade bias.
    pub shade_lost: bool,
}

/// One frame of a drag: the held end, the end under the finger, and the drawn route's trip time.
#[derive(Clone, Copy, Debug)]
pub struct DragRequest {
    /// The departure.
    pub clock: LocalClock,
    /// The lens's weights and switches.
    pub weights: Weights,
    /// The end being held, which the drag's solver is rooted at.
    pub anchor: Snap,
    /// The end being moved.
    pub moving: Snap,
    /// 0 for a destination drag; for a start drag, the drawn route's trip time.
    pub anchor_seconds: f64,
}

impl Router {
    /// Answers a route request through the slider cache, as the worker's "route" message.
    pub fn answer_route(&mut self, request: &RouteRequest) -> RouteReply {
        let prepared = self.prepare(&request.clock, &request.weights);
        let cached = self.route(&request.start, &request.dest, &request.weights);
        RouteReply {
            result: cached.result,
            changed: cached.changed,
            shade_rebuilt: prepared.shade_rebuilt,
            shade_lost: prepared.shade.is_some(),
        }
    }

    /// Answers one drag frame, as the worker's "drag:move" message; call `drag_start` first.
    pub fn answer_drag(&mut self, request: &DragRequest) -> RouteReply {
        let prepared = self.prepare(&request.clock, &request.weights);
        self.wind_for(request.clock.epoch_ms as f64, &[request.anchor.edge]);
        RouteReply {
            result: self.drag_move(
                &request.anchor,
                &request.moving,
                &request.weights,
                request.anchor_seconds,
            ),
            changed: true,
            shade_rebuilt: prepared.shade_rebuilt,
            shade_lost: prepared.shade.is_some(),
        }
    }

    /// Answers a request for Google Maps pins along a route's steps, as the worker's "waypoints".
    pub fn answer_waypoints(
        &mut self,
        clock: &LocalClock,
        weights: &Weights,
        steps: &[RouteStep],
    ) -> WaypointPlan {
        self.prepare(clock, weights);
        let ends: Vec<usize> = steps
            .first()
            .into_iter()
            .chain(steps.last())
            .map(|step| step.edge)
            .collect();
        self.wind_for(clock.epoch_ms as f64, &ends);
        self.waypoints(steps, weights, MAX_WAYPOINTS)
    }
}
