# hylla-shell-integration (zprofile)
#
# See zshenv.zsh for the rationale on the trailing `:`.
{
  _hylla_user_zdotdir="${HYLLA_USER_ZDOTDIR:-$HOME}"
  [ -f "$_hylla_user_zdotdir/.zprofile" ] && source "$_hylla_user_zdotdir/.zprofile"
  unset _hylla_user_zdotdir
}
:
