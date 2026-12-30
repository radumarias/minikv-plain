# 5. The same store on several computers

What the user wrote:

> One computer can break or be switched off, and then my scripts have nothing to work with. I want to run the store on three computers that all hold the same. On each one I start `minikv <dir> node ID ADDR,ADDR,ADDR`, with the same list everywhere, and my scripts send lines like `put milk 2` or `get milk` to any of them over the network. As long as more than half of the computers run and reach each other, everything works. When one of them says `ok`, the data is safe on more than half of them, so if one breaks for good, nothing is lost. One that was away catches up by itself. They must never tell me different things: what was answered with `ok` is there for everybody who asks later. For example, I send `put milk 2` to the first computer and get `ok 1`. Then I pull its plug, and a few seconds later `get milk` on one of the other two gives `value 2`.
