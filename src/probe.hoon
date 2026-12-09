::  What a probe takes with it to the ship.
::
::    A probe is one call into this core, sent with the arms that call needs
::    and no others. The ship parses a probe afresh on every request and is
::    slower the longer it is, so the comments and the layout stay behind:
::    see compact() in probe.rs.
::
::    The value being looked into is a noun whose type the client holds, so
::    nothing here is typed more closely than it has to be. A place inside a
::    noun is given as an axis.
::
|%
::  +tag: an answer headed by its mug, or 0 if that is the mug already known
::
::    A mug is never 0, so 0 serves when nothing is known.
::
++  tag
  |=  [known=@ answer=*]
  =/  sum  (mug answer)
  ?:  =(sum known)
    0
  [sum answer]
::  +as-list, +as-tree: a noun known to be a list, or a tree, as one
::
::    A map and a set are both trees. The cast goes through the type alone,
::    where a mold would walk the whole noun.
::
++  as-list
  |=  noun=*
  !<((list) [-:!>(*(list)) noun])
::
++  as-tree
  |=  noun=*
  !<((tree) [-:!>(*(tree)) noun])
::  +list-length, +tree-size: how many items a list has, or a tree
::
::    These are what a caller names to have something counted.
::
++  list-length
  |=  noun=*
  (lent (as-list noun))
::
++  tree-size
  |=  noun=*
  ~(wyt in (as-tree noun))
::  +prune: a noun cut down to a budget of cells
::
::    An atom of up to 64 bytes is given as it is, and a larger one as
::    [0 size first-64-bytes]. A cell is given as [1 head tail] while the
::    budget lasts, and whatever is past it as [2 0].
::
++  prune
  |=  [noun=* budget=@ud]
  ^-  [pruned=* budget=@ud]
  ?@  noun
    :_  budget
    ?:  (lte (met 3 noun) 64)
      noun
    [0 (met 3 noun) (end [3 64] noun)]
  ?:  =(0 budget)
    [[2 0] 0]
  =/  head  $(noun -.noun, budget (dec budget))
  =/  tail  $(noun +.noun, budget budget.head)
  [[1 pruned.head pruned.tail] budget.tail]
::  +root: the mug of a root's type, and its value pruned
::
++  root
  |=  [=vase budget=@ud]
  [(mug p.vase) pruned:(prune q.vase budget)]
::  +typed-root: the same with the type itself, as a cape, for a first look
::
::    The mug in front is the mug of what +root gives, so that the root can
::    be asked about again without its type.
::
++  typed-root
  |=  [=vase budget=@ud]
  =/  [type-mug=@ pruned=*]  (root vase budget)
  [(mug [type-mug pruned]) type-mug ~(dole us p.vase) pruned]
::  +fields: the parts of a noun at some axes, each pruned and maybe counted
::
::    .count is the gate to count a part with, where it is one to count:
::    +list-length or +tree-size. The count is 0 without one.
::
++  fields
  |=  [noun=* asks=(list [axis=@ budget=@ud count=(unit $-(* @))])]
  %+  turn  asks
  |=  [axis=@ budget=@ud count=(unit $-(* @))]
  =/  part  .*(noun [0 axis])
  :-  pruned:(prune part budget)
  ?~  count
    0
  (u.count part)
::  +list-page: the length of a list, and a run of its items pruned
::
++  list-page
  |=  [noun=* offset=@ud limit=@ud budget=@ud]
  =/  items  (as-list noun)
  :-  (lent items)
  %+  turn  (scag limit (slag offset items))
  |=  item=*
  pruned:(prune item budget)
::  +walk: a run of the nodes of a tree, in order
::
::    Gives at most .limit nodes, starting after the node at the axis
::    .cursor, or from the beginning if that is 0, and going backwards if
::    .descending. Each comes as [axis item], the last one reached first.
::    Only the nodes given and the way down to the cursor are touched.
::
++  walk
  |=  [node=(tree) cursor=@ limit=@ud descending=?]
  =|  rows=(list [axis=@ item=*])
  =/  axis=@  1
  |-
  ^-  [rows=(list [axis=@ item=*]) limit=@ud]
  ?:  |(=(0 limit) ?=(~ node))
    [rows limit]
  ::  the two sides of the node in the order the walk takes them, and the
  ::  axis of each
  ::
  =/  [first=(tree) second=(tree) first-axis=@ second-axis=@]
    ?:  descending
      [r.node l.node 7 6]
    [l.node r.node 6 7]
  ::  a cursor to a node under this one starts with the axis of the side
  ::  that node is on, and goes .onward from there
  ::
  =/  [side=@ onward=@]
    ?:  (lte cursor 1)
      [0 0]
    [(peg 3 (cap (mas cursor))) (mas (mas cursor))]
  ::  the cursor is this node or on the second side, so this node and the
  ::  first side came before it
  ::
  ?:  |(=(1 cursor) =(side second-axis))
    $(node second, axis (peg axis second-axis), cursor onward)
  =/  done  $(node first, axis (peg axis first-axis), cursor onward)
  ?:  =(0 limit.done)
    done
  %=  $
    node  second
    axis  (peg axis second-axis)
    cursor  0
    rows  [[axis n.node] rows.done]
    limit  (dec limit.done)
  ==
::  +row: the item of a node of a tree with its axis, pruned
::
::    .budgets is one budget for the item, or where the item is a
::    [key value] pair, one for each.
::
++  row
  |=  [axis=@ item=* budgets=$@(@ud [key=@ud value=@ud])]
  :-  axis
  ?@  budgets
    pruned:(prune item budgets)
  ?@  item
    [item 0]
  [pruned:(prune -.item key.budgets) pruned:(prune +.item value.budgets)]
::  +tree-page: a run of the nodes of a map or a set, as rows
::
::    In front goes the number of nodes in all, if there is a gate to count
::    them with, and 0 if not: see +fields.
::
++  tree-page
  |=  $:  noun=*
          cursor=@
          limit=@ud
          descending=?
          budgets=$@(@ud [key=@ud value=@ud])
          count=(unit $-(* @))
      ==
  :-  ?~(count 0 (u.count noun))
  %+  turn  rows:(walk (as-tree noun) cursor limit descending)
  |=  [axis=@ item=*]
  (row axis item budgets)
::  +literal: the atom that the text of a literal stands for
::
::    The text is parsed and never run. Text that is not a literal crashes.
::
++  literal
  |=  text=@
  =/  parsed  (slay text)
  ?>  ?=([~ %$ *] parsed)
  q.p.u.parsed
::  +find-key: the axis of the node of a tree that holds a key, or 0
::
::    .paired says the items are [key value] pairs. Goes down the way a map
::    or a set is ordered, which takes one node a level.
::
++  find-key
  |=  [node=(tree) key=* paired=?]
  =/  axis=@  1
  |-
  ^-  @
  ?~  node
    0
  =/  here  ?:(paired -.n.node n.node)
  ?:  =(key here)
    axis
  ?:  (gor key here)
    $(node l.node, axis (peg axis 6))
  $(node r.node, axis (peg axis 7))
::  +scan-key: the same, by looking at every node
::
::    For a tree kept in an order of its own, as a mop is.
::
++  scan-key
  |=  [node=(tree) key=* paired=? axis=@]
  ^-  @
  ?~  node
    0
  ?:  =(key ?:(paired -.n.node n.node))
    axis
  =/  left  $(node l.node, axis (peg axis 6))
  ?.  =(0 left)
    left
  $(node r.node, axis (peg axis 7))
::  +lookup: the row of the node of a tree that holds a key
::
::    0 if no node holds it, and 1 if the key could not be made. The key
::    comes as a trap because making it can crash: see +literal.
::
++  lookup
  |=  [noun=* key=(trap) budgets=$@(@ud [key=@ud value=@ud])]
  =/  made  (mule key)
  ?:  ?=(%| -.made)
    1
  =/  tree  (as-tree noun)
  =/  paired  ?=(^ budgets)
  =/  axis  (find-key tree p.made paired)
  =?  axis  =(0 axis)  (scan-key tree p.made paired 1)
  ?:  =(0 axis)
    0
  (row axis .*(noun [0 (peg axis 2)]) budgets)
--
