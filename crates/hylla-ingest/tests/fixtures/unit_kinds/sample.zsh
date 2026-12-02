# Declaration constructs a zsh script can carry.
typeset -a items=(one two)

greet() {
  print "hello $1"
}

function farewell {
  print "bye $*"
}

for item in $items; do
  greet $item
done
farewell all
