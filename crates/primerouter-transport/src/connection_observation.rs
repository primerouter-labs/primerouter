//! Observe real reqwest connection establishment (including TLS for HTTPS), never pool hits.
use crate::observation::Activity;
use primerouter_core::observation::ObservationOutcome;
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};
use tower_layer::Layer;
use tower_service::Service;
use tracing::Instrument;

#[derive(Clone)]
pub(crate) struct ConnectionObservationLayer;
impl<S> Layer<S> for ConnectionObservationLayer {
    type Service = ConnectionObservation<S>;
    fn layer(&self, inner: S) -> Self::Service {
        ConnectionObservation(inner)
    }
}
#[derive(Clone)]
pub(crate) struct ConnectionObservation<S>(S);
impl<S, T> Service<T> for ConnectionObservation<S>
where
    S: Service<T>,
    S::Future: Send + 'static,
    S::Response: 'static,
    S::Error: 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;
    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.0.poll_ready(context)
    }
    fn call(&mut self, request: T) -> Self::Future {
        let future = self.0.call(request);
        let parent = tracing::Span::current();
        Box::pin(
            async move {
                let mut observation = Activity::new("transport.reqwest.connection");
                let result = future.await;
                observation.finish(if result.is_ok() {
                    ObservationOutcome::Success
                } else {
                    ObservationOutcome::Error
                });
                result
            }
            .instrument(parent),
        )
    }
}
