use campfire_networking::session::RoomConnection;

impl campfire_application::screen_share::ShareTarget<crate::media::share_session::ShareRequest<'_>>
    for RoomConnection
{
    type Preparation = crate::media::share_session::PreparedShare;

    fn prepare_share(
        &self,
        request: crate::media::share_session::ShareRequest<'_>,
    ) -> Self::Preparation {
        let (screen, system_audio, pressure) = self.sharing_output();
        Self::Preparation::start(request, screen.clone(), system_audio, pressure.clone())
    }
}
