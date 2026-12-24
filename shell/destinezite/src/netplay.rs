use fluxemu_netplay::TransportRegistry;

pub fn transports() -> TransportRegistry {
    TransportRegistry::new().with(fluxemu_transport_tcp::Transport)
}
