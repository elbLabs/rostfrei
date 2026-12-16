#![allow(
    clippy::panic_in_result_fn,
    reason = "integration assertions report behavior failures"
)]

use async_trait::async_trait;
mod support;
rostfrei::install_macro_support!();
use bike_rental::demo::{demo_fixture, demo_stream, seed_demo};
use futures_util::{StreamExt as _, TryStreamExt as _};
use rostfrei::messaging::{
    ConsumerConfig, DeliveryDisposition, IntegrationEventAddress, MessageDelivery, MessageHandler,
};
use rostfrei::nats::{NatsConnectionConfig, connect};
use rostfrei::tracer::{
    ExposeTracePayloadsForLocalDevelopment, NatsApplication, NatsHostError, NatsRuntime,
    NatsRuntimeConfig, ObservationFeed, ObservationScope, ObservationStatus, OperationMode,
    TracerConfig, http::HttpConfig,
};
use rostfrei::{ApplicationName, CommittedEventContext, IntegrationEvent, IntegrationEventBus};
use serde::{Deserialize, Serialize};
use std::{error::Error, sync::Arc, time::Duration};
use support::tracer;

#[derive(Deserialize, Serialize)]
struct ProducerChanged;
impl IntegrationEvent for ProducerChanged {
    const EVENT_NAME: &'static str = "producer-changed";
    const SCHEMA_VERSION: u32 = 1;
    const BOUNDED_CONTEXT: Option<&'static str> = Some("producer");
}

struct RentAfterChange;
impl rostfrei::IntegrationCommandMapper<ProducerChanged> for RentAfterChange {
    type Command = support::RentBicycle;
    type Error = &'static str;
    fn map(&self, _: &ProducerChanged) -> Result<Self::Command, Self::Error> {
        Ok(Self::Command {
            fleet_id: bike_rental::rental_fleet::FleetId::new("city-fleet").ok_or("fleet")?,
            bicycle_id: bike_rental::rental_fleet::BicycleId::new("bike-42").ok_or("bicycle")?,
        })
    }
}

// Same local event name/schema, distinct producing context and payload codec.
#[derive(Deserialize, Serialize)]
struct OtherProducerChanged {
    note: String,
}
impl IntegrationEvent for OtherProducerChanged {
    const EVENT_NAME: &'static str = ProducerChanged::EVENT_NAME;
    const SCHEMA_VERSION: u32 = ProducerChanged::SCHEMA_VERSION;
    const BOUNDED_CONTEXT: Option<&'static str> = Some("other-producer");
}

struct RecordIntegration(tokio::sync::mpsc::UnboundedSender<IntegrationEventAddress>);
#[async_trait]
impl MessageHandler<IntegrationEventAddress> for RecordIntegration {
    async fn handle(
        &self,
        delivery: MessageDelivery<IntegrationEventAddress>,
    ) -> DeliveryDisposition {
        let _ = self.0.send(delivery.address().clone());
        DeliveryDisposition::Acknowledge
    }
}

async fn broker_evidence(
    connection: &rostfrei::nats::NatsConnection,
    runtime: &NatsRuntime,
) -> Result<serde_json::Value, Box<dyn Error + Send + Sync>> {
    let topology = runtime.config().messaging.topology();
    let mut streams = Vec::new();
    for name in [
        runtime.config().event_store.stream_name(),
        topology.integration_event_stream().as_str(),
        topology.quarantine_stream().as_str(),
    ] {
        let stream = connection.jetstream().get_stream(name).await?;
        let info = stream.cached_info();
        let consumers: Vec<_> = stream.consumers().take(16).try_collect().await?;
        let consumers: Vec<_> = consumers
            .iter()
            .map(|consumer| {
                serde_json::json!({
                    "name": consumer.name,
                    "filter": consumer.config.filter_subject,
                    "delivered": consumer.delivered.stream_sequence,
                    "ack_floor": consumer.ack_floor.stream_sequence,
                    "pending": consumer.num_pending,
                    "ack_pending": consumer.num_ack_pending,
                    "redelivered": consumer.num_redelivered,
                    "ack_wait_ms": consumer.config.ack_wait.as_millis(),
                    "waiting": consumer.num_waiting,
                })
            })
            .collect();
        let mut messages = Vec::new();
        for sequence in (info.state.first_sequence..=info.state.last_sequence).take(16) {
            if sequence == 0 {
                continue;
            }
            let stored = stream.get_raw_message(sequence).await?;
            let payload: serde_json::Value = serde_json::from_slice(&stored.payload)?;
            let identity = payload.get("event").unwrap_or(&payload);
            messages.push(serde_json::json!({
                "sequence": sequence,
                "subject": stored.subject.as_str(),
                "id": identity.get("eventId").or_else(|| identity.get("message_id")),
                "event_type": identity.get("eventType"),
                "correlation": identity.get("correlationId").or_else(|| identity.get("correlation_id")),
                "causation": identity.get("causationId").or_else(|| identity.get("causation_id")),
                "quarantine_reason": payload.get("reason"),
            }));
        }
        streams.push(serde_json::json!({
            "name": name,
            "subjects": info.config.subjects,
            "state": {"messages": info.state.messages, "last_sequence": info.state.last_sequence},
            "consumers": consumers,
            "messages": messages,
        }));
    }
    Ok(serde_json::json!({
        "scope": format!("{:?}", runtime.config().context.traffic_scope()),
        "streams": streams,
    }))
}

#[tokio::test]
async fn typed_handler_subscribes_to_declared_producer() -> Result<(), Box<dyn Error + Send + Sync>>
{
    let connection = connect(&NatsConnectionConfig::new(
        "producer-routing",
        rostfrei::testing::integration::nats_url()?,
    ))
    .await?;
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let application = ApplicationName::new(format!("producer-routing-{suffix}"))?;
    let (sender, mut received) = tokio::sync::mpsc::unbounded_channel();
    let mut bindings = tracer::bindings()?;
    bindings.register_integration_handler::<ProducerChanged, _>(RecordIntegration(sender));
    let host = NatsApplication::builder(
        application.test_bounded_context("bike-rental")?,
        connection.clone(),
        Arc::new(bindings),
    )?
    .with_fresh_completed_outcome_epoch("producer-routing")?
    .with_default_test_fixture(demo_fixture()?)
    .provision_and_start()
    .await?;
    let producer = application
        .test_bounded_context(ProducerChanged::BOUNDED_CONTEXT.ok_or("producer context")?)?;
    let expected = producer.integration_event_address(ProducerChanged::EVENT_NAME)?;
    let actual = host
        .runtime()
        .config()
        .integrations
        .last()
        .ok_or("subscription")?
        .address();
    println!("declared producer address: {expected}; host subscription: {actual}");
    let history = host.runtime().store().load(&demo_stream()).await?;
    let source = history.first().ok_or("source fixture event")?;
    let adapter = Arc::new(
        connection.messaging_adapter(host.runtime().config().messaging.topology().clone()),
    );
    IntegrationEventBus::new(producer, adapter)
        .publish(CommittedEventContext::new(source)?, ProducerChanged)
        .await?;
    let observed = tokio::time::timeout(Duration::from_secs(2), received.recv()).await;
    host.shutdown().await?;
    connection.drain().await?;
    assert!(
        observed.is_ok(),
        "declared producer event was not delivered: {observed:?}"
    );
    assert_eq!(observed?, Some(expected));
    Ok(())
}

#[tokio::test]
#[allow(
    clippy::too_many_lines,
    reason = "typed mapping and scope isolation form one end-to-end scenario"
)]
async fn typed_mapper_dispatches_across_contexts_with_scoped_causal_evidence()
-> Result<(), Box<dyn Error + Send + Sync>> {
    let connection = connect(&NatsConnectionConfig::new(
        "producer-mapper",
        rostfrei::testing::integration::nats_url()?,
    ))
    .await?;
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let application = ApplicationName::new(format!("producer-mapper-{suffix}"))?;
    let (sender, mut other_received) = tokio::sync::mpsc::unbounded_channel();
    let mut bindings = tracer::bindings()?;
    // The application supplies only the typed business mapper: no bus, subject or durable.
    bindings.register_integration_command::<ProducerChanged, _>(RentAfterChange);
    bindings.register_integration_handler::<OtherProducerChanged, _>(RecordIntegration(sender));
    let bindings = Arc::new(bindings);
    let normal = Arc::new(
        NatsRuntime::provision(
            connection.clone(),
            NatsRuntimeConfig::new(application.bounded_context("bike-rental")?, &bindings, 1)?
                .with_fresh_completed_outcome_epoch("producer-routing")?,
            bindings.clone(),
        )
        .await?,
    );
    seed_demo(&normal.store()).await?;
    let feed = ObservationFeed::new(application.clone(), ObservationScope::Test);
    let tracer_config = TracerConfig::new(
        tokio::net::TcpListener::bind("127.0.0.1:0").await?,
        HttpConfig::new("control")?,
    )
    .with_dispatch_runtime(normal.clone())
    .with_continuous_observation(feed.clone())
    .with_trace_payload_policy(Arc::new(ExposeTracePayloadsForLocalDevelopment));
    let host = NatsApplication::builder(
        application.test_bounded_context("bike-rental")?,
        connection.clone(),
        bindings,
    )?
    .with_fresh_completed_outcome_epoch("producer-routing")?
    .with_default_test_fixture(demo_fixture()?)
    .with_tracer(Some(tracer_config))
    .provision_and_start()
    .await?;
    let integrations = &host.runtime().config().integrations;
    let fallback = integrations.first().ok_or("fallback subscription")?;
    assert_eq!(
        fallback.address(),
        &host
            .runtime()
            .config()
            .context
            .integration_event_address(bike_rental::BICYCLE_RENTAL_STARTED_EVENT_NAME)?
    );
    let foreign: Vec<_> = integrations
        .iter()
        .filter(|c| c.address().name() == ProducerChanged::EVENT_NAME)
        .collect();
    assert_eq!(foreign.len(), 2);
    assert!(
        foreign
            .iter()
            .all(|c| c.durable_name().context() == "bike-rental"
                && c.address().context() != "bike-rental")
    );
    assert_ne!(
        foreign.first().ok_or("first")?.durable_name(),
        foreign.last().ok_or("last")?.durable_name()
    );

    for runtime in [host.runtime(), &normal] {
        let source_history = runtime.store().load(&demo_stream()).await?;
        let source = source_history.first().ok_or("source fixture")?;
        let committed = CommittedEventContext::new(source)?;
        let producer = application.bounded_context_in_scope(
            runtime.config().context.traffic_scope(),
            ProducerChanged::BOUNDED_CONTEXT.ok_or("producer")?,
        )?;
        let bus = IntegrationEventBus::new(
            producer,
            Arc::new(connection.messaging_adapter(runtime.config().messaging.topology().clone())),
        );
        let publication = bus.publish(committed.clone(), ProducerChanged).await?;
        let history = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let history = runtime.store().load(&demo_stream()).await?;
                if history.len() == 3 {
                    return Ok::<_, rostfrei::EventStoreError>(history);
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(|_| {
            format!(
                "mapped domain event timed out in {:?}",
                runtime.config().context.traffic_scope()
            )
        })??;
        let rented = history.last().ok_or("mapped command event")?;
        assert_eq!(rented.event_type(), "bicycle-rented");
        assert_eq!(rented.correlation_id(), source.correlation_id());
        let mut responses = connection
            .jetstream()
            .get_stream(
                runtime
                    .config()
                    .messaging
                    .topology()
                    .command_response_stream()
                    .as_str(),
            )
            .await?;
        // Domain commit precedes response publication; wait for actual response
        // evidence rather than treating readable history as its acknowledgement.
        let sequence = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let sequence = responses.info().await?.state.last_sequence;
                if sequence > 0 {
                    return Ok::<_, Box<dyn Error + Send + Sync>>(sequence);
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(|_| {
            format!(
                "mapped command response timed out in {:?}",
                runtime.config().context.traffic_scope()
            )
        })??;
        let response = responses.get_raw_message(sequence).await?;
        let response: rostfrei::messaging::CommandResponse =
            serde_json::from_slice(&response.payload)?;
        assert_eq!(
            rented.causation_id().map(rostfrei::CausationId::as_str),
            Some(response.command_message_id().as_str())
        );
        assert!(matches!(
            response.outcome(),
            rostfrei::messaging::CommandResponseOutcome::Accepted
        ));
        let duplicate = bus.publish(committed, ProducerChanged).await?;
        assert_eq!(duplicate.message_id(), publication.message_id());
        assert!(duplicate.duplicate());
        if runtime.config().context.traffic_scope() == rostfrei::TrafficScope::Test {
            assert_eq!(
                normal.store().load(&demo_stream()).await?.len(),
                2,
                "Test mapper touched Normal history"
            );
        }
    }
    assert_eq!(host.runtime().store().load(&demo_stream()).await?.len(), 3);
    let history = host.runtime().store().load(&demo_stream()).await?;
    let source = history.first().ok_or("source")?;
    let other = application
        .test_bounded_context(OtherProducerChanged::BOUNDED_CONTEXT.ok_or("producer")?)?;
    IntegrationEventBus::new(
        other.clone(),
        Arc::new(
            connection.messaging_adapter(host.runtime().config().messaging.topology().clone()),
        ),
    )
    .publish(
        CommittedEventContext::new(source)?,
        OtherProducerChanged {
            note: "other codec".into(),
        },
    )
    .await?;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), other_received.recv()).await?,
        Some(other.integration_event_address(OtherProducerChanged::EVENT_NAME)?)
    );
    let observed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let snapshot = feed.snapshot();
            if let Some(summary) = snapshot.items.iter().find(|flow| flow.message_count == 4) {
                let flow = feed.flow(&summary.id)?;
                assert!(
                    flow.message_series
                        .messages()
                        .iter()
                        .any(|message| message.payload()
                            == Some(&serde_json::json!({"note":"other codec"})))
                );
                assert_eq!(
                    snapshot.discarded_messages, "0",
                    "producer-specific codecs must not collide"
                );
                return Ok::<_, Box<dyn Error + Send + Sync>>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    if observed.is_err() {
        let snapshot = feed.snapshot();
        let test_evidence = broker_evidence(&connection, host.runtime()).await?;
        let normal_evidence = broker_evidence(&connection, &normal).await?;
        host.shutdown().await?;
        connection.drain().await?;
        return Err(format!(
            "producer observation timed out: {snapshot:?}; Test broker: {test_evidence}; Normal broker: {normal_evidence}"
        ).into());
    }
    observed??;
    host.shutdown().await?;
    connection.drain().await?;
    Ok(())
}

struct PausedIntegration {
    entered: tokio::sync::mpsc::UnboundedSender<()>,
    release: Arc<tokio::sync::Notify>,
    completed: tokio::sync::mpsc::UnboundedSender<()>,
}

#[async_trait]
impl MessageHandler<IntegrationEventAddress> for PausedIntegration {
    async fn handle(&self, _: MessageDelivery<IntegrationEventAddress>) -> DeliveryDisposition {
        let _ = self.entered.send(());
        self.release.notified().await;
        let _ = self.completed.send(());
        DeliveryDisposition::Acknowledge
    }
}

#[tokio::test]
#[allow(
    clippy::too_many_lines,
    reason = "attachment, replacement and failure share one paused delivery"
)]
async fn attaching_observation_preserves_an_in_flight_integration_handler()
-> Result<(), Box<dyn Error + Send + Sync>> {
    let connection = connect(&NatsConnectionConfig::new(
        "producer-attach-observer",
        rostfrei::testing::integration::nats_url()?,
    ))
    .await?;
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let application = ApplicationName::new(format!("producer-observer-{suffix}"))?;
    let (entered, mut started) = tokio::sync::mpsc::unbounded_channel();
    let (completed, mut finished) = tokio::sync::mpsc::unbounded_channel();
    let release = Arc::new(tokio::sync::Notify::new());
    let mut bindings = tracer::bindings()?;
    bindings.register_integration_handler::<ProducerChanged, _>(PausedIntegration {
        entered,
        release: release.clone(),
        completed,
    });
    let host = NatsApplication::builder(
        application.test_bounded_context("bike-rental")?,
        connection.clone(),
        Arc::new(bindings),
    )?
    .with_fresh_completed_outcome_epoch("observer-attachment")?
    .with_default_test_fixture(demo_fixture()?)
    .provision_and_start()
    .await?;
    let history = host.runtime().store().load(&demo_stream()).await?;
    let source = history.first().ok_or("source fixture event")?;
    IntegrationEventBus::new(
        application.test_bounded_context("producer")?,
        Arc::new(
            connection.messaging_adapter(host.runtime().config().messaging.topology().clone()),
        ),
    )
    .publish(CommittedEventContext::new(source)?, ProducerChanged)
    .await?;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), started.recv()).await?,
        Some(())
    );
    let feed = ObservationFeed::new(application.clone(), ObservationScope::Test);
    let tracer = host
        .runtime()
        .tracer_builder()
        .with_continuous_observation(feed.clone())
        .build()?;
    // The second attachment replaces the same named source.
    for _ in 0..2 {
        host.runtime()
            .attach_observer(tracer.correlation_observer(OperationMode::Test))
            .await?;
        assert!(host.runtime().has_correlation_observer().await);
        assert_eq!(feed.snapshot().status, ObservationStatus::Live);
    }
    let unavailable_feed = ObservationFeed::new(application, ObservationScope::Test);
    let occupied = unavailable_feed.source("bike-rental")?;
    let invalid_tracer = host
        .runtime()
        .tracer_builder()
        .with_continuous_observation(unavailable_feed)
        .build()?;
    let failed = host
        .runtime()
        .attach_observer(invalid_tracer.correlation_observer(OperationMode::Test))
        .await;
    assert!(matches!(failed, Err(NatsHostError::Observation(_))));
    assert!(!host.runtime().has_correlation_observer().await);
    assert_eq!(feed.snapshot().status, ObservationStatus::Unavailable);
    drop(occupied);
    host.runtime()
        .attach_observer(tracer.correlation_observer(OperationMode::Test))
        .await?;
    assert!(host.runtime().has_correlation_observer().await);
    assert_eq!(feed.snapshot().status, ObservationStatus::Live);
    release.notify_one();
    let completed = tokio::time::timeout(Duration::from_secs(2), finished.recv()).await;
    let evidence = if completed.is_err() {
        Some(broker_evidence(&connection, host.runtime()).await?)
    } else {
        None
    };
    host.shutdown().await?;
    assert_eq!(feed.snapshot().status, ObservationStatus::Unavailable);
    connection.drain().await?;
    assert!(
        matches!(completed, Ok(Some(()))),
        "observer attachment cancelled the running handler: {completed:?}; broker: {evidence:?}",
    );
    Ok(())
}

// A second wire version of the same producer contract shares its address.
#[derive(Deserialize, Serialize)]
struct ProducerChangedV2 {
    note: String,
}
impl IntegrationEvent for ProducerChangedV2 {
    const EVENT_NAME: &'static str = ProducerChanged::EVENT_NAME;
    const SCHEMA_VERSION: u32 = 2;
    const BOUNDED_CONTEXT: Option<&'static str> = ProducerChanged::BOUNDED_CONTEXT;
}

// An explicitly declared own context aliases the undeclared fallback address.
#[derive(Deserialize, Serialize)]
struct OwnRentalStarted;
impl IntegrationEvent for OwnRentalStarted {
    const EVENT_NAME: &'static str = bike_rental::BICYCLE_RENTAL_STARTED_EVENT_NAME;
    const SCHEMA_VERSION: u32 = 2;
    const BOUNDED_CONTEXT: Option<&'static str> = Some("bike-rental");
}

#[test]
fn handlers_competing_for_one_integration_address_are_rejected_before_provisioning()
-> Result<(), Box<dyn Error + Send + Sync>> {
    let context = ApplicationName::new("ambiguous-subscription")?.bounded_context("bike-rental")?;
    let (sender, _received) = tokio::sync::mpsc::unbounded_channel();
    let mut versions = tracer::bindings()?;
    versions.register_integration_command::<ProducerChanged, _>(RentAfterChange);
    versions
        .register_integration_handler::<ProducerChangedV2, _>(RecordIntegration(sender.clone()));
    let mut aliased = tracer::bindings()?;
    aliased.register_integration_handler::<OwnRentalStarted, _>(RecordIntegration(sender.clone()));
    let mut repeated = tracer::bindings()?;
    repeated.register_integration_command::<ProducerChanged, _>(RentAfterChange);
    repeated.register_integration_command::<ProducerChanged, _>(RentAfterChange);
    let foreign = context
        .application()
        .bounded_context("producer")?
        .integration_event_address(ProducerChanged::EVENT_NAME)?;
    let local = context.integration_event_address(OwnRentalStarted::EVENT_NAME)?;
    for (case, bindings, expected) in [
        ("versions", versions, &foreign),
        ("aliased", aliased, &local),
        ("repeated", repeated, &foreign),
    ] {
        let error = NatsRuntimeConfig::new(context.clone(), &bindings, 1)
            .err()
            .ok_or_else(|| {
                format!("{case}: one durable would split deliveries between handlers")
            })?;
        assert!(
            matches!(&error, NatsHostError::DuplicateIntegrationSubscription {
                context: consumer, address
            } if consumer == context.name() && address == expected),
            "{case}: {error}"
        );
        assert!(
            error.to_string().contains(expected.as_str()),
            "{case}: {error}"
        );
    }
    let mut distinct = tracer::bindings()?;
    distinct.register_integration_command::<ProducerChanged, _>(RentAfterChange);
    distinct.register_integration_handler::<OtherProducerChanged, _>(RecordIntegration(sender));
    NatsRuntimeConfig::new(context, &distinct, 1)?;
    Ok(())
}

#[tokio::test]
async fn manually_renaming_a_second_subscription_cannot_bypass_validation()
-> Result<(), Box<dyn Error + Send + Sync>> {
    let connection = connect(&NatsConnectionConfig::new(
        "duplicate-subscription",
        rostfrei::testing::integration::nats_url()?,
    ))
    .await?;
    let context = ApplicationName::new(format!("routing-{}", uuid::Uuid::now_v7()))?
        .test_bounded_context("bike-rental")?;
    let mut config =
        NatsRuntimeConfig::new(context.clone(), &tracer::bindings()?, 1)?.with_fresh_outcomes()?;
    let expected = context.integration_event_address(OwnRentalStarted::EVENT_NAME)?;
    config.integrations.push(ConsumerConfig::new(
        context.consumer_name("renamed", 1)?,
        context.durable_name("renamed", 1)?,
        expected.clone(),
        Duration::from_secs(45),
        Duration::from_secs(30),
        4,
        5,
    )?);
    let result = config.provision(&connection).await;
    let messaging = connection
        .verify_application_messaging(&config.messaging)
        .await;
    connection.drain().await?;
    assert!(matches!(
        result,
        Err(NatsHostError::DuplicateIntegrationSubscription { address, .. }) if address == expected
    ));
    assert!(matches!(
        messaging,
        Err(rostfrei::nats::NatsError::StreamNotFound)
    ));
    Ok(())
}
