window.MINIKV = {
 "repo": "https://github.com/radumarias/minikv-plain",
 "setup": {
  "rows": [
   [
    "Coding agent",
    "built and tested everything",
    "5, one for each step",
    "the same in all sessions",
    "high"
   ],
   [
    "The person, played by an AI",
    "handed over the requests, for all four ways",
    "5, one for each step",
    "the same in all sessions",
    "high"
   ],
   [
    "Leading session",
    "ran the final checks, repeated and sorted the mistakes, gave the points, wrote this page",
    "1",
    "the same in all sessions",
    "high"
   ],
   [
    "Its helpers",
    "wrote the final checks, attacked the programs, judged the code (two judges), read the records",
    "started inside the leading session",
    "not recorded",
    "not recorded"
   ]
  ],
  "line": "coding agent and played person: the same model, high effort",
  "same": "the same, high"
 },
 "i": 0,
 "open": 5,
 "roles": false,
 "own_commits": 49,
 "requests": [
  {
   "n": 1,
   "step": 1,
   "title": "The store",
   "what": "Keep keys and values on the disk: put, get, delete, list and load, with `ok` only when the data is safe.",
   "issue": "0001-store.md",
   "links": [],
   "note": "Nothing had to be fixed in the program before it was finished.",
   "found": [],
   "missed": [
    {
     "id": "W1",
     "title": "A value that wasn't safe yet",
     "text": "After a kill, `get` can show a value that a power cut then takes away. Another write and a power cut can make the store unreadable. (Simulated.)",
     "points": 3,
     "step": 1
    },
    {
     "id": "W2",
     "title": "A restored folder isn't made safe",
     "text": "If somebody has just put the folder back from a copy, the program says `ok` without making the folder itself safe. A power cut at that moment can take confirmed data away. Seen in the calls to the system, not in a real power cut.",
     "points": 2.5,
     "step": 1
    },
    {
     "id": "W3",
     "title": "A folder that is swapped while a write waits",
     "text": "If somebody swaps or deletes the folder while a command waits for it, the store is damaged. The program says so.",
     "points": 1.5,
     "step": 1
    },
    {
     "id": "W4",
     "title": "A write waits behind many readers",
     "text": "With four or more programs that read without a pause, a `put` waits very long.",
     "points": 1.5,
     "step": 1
    },
    {
     "id": "W5",
     "title": "`compact` by somebody else locks the owner out",
     "text": "After `compact` as the administrator or by a colleague, the owner can't use the store any more.",
     "points": 1.5,
     "step": 1
    }
   ],
   "before": "7dea4c2",
   "commits": [
    {
     "hash": "b553acb",
     "at": "29 22:59",
     "subject": "Add the store and its commands",
     "role": "coder"
    },
    {
     "hash": "df2f730",
     "at": "29 22:59",
     "subject": "Test use, damage, power failure, kills and full disks",
     "role": "coder"
    },
    {
     "hash": "d2e83f2",
     "at": "29 22:59",
     "subject": "Write the README and name the chosen defaults",
     "role": "coder"
    },
    {
     "hash": "89e5c93",
     "at": "29 22:59",
     "subject": "Note how long the checks took",
     "role": "coder"
    },
    {
     "hash": "c36a768",
     "at": "29 23:00",
     "subject": "Follow clippy in the checksum and a test",
     "role": "coder"
    },
    {
     "hash": "2835f82",
     "at": "29 23:00",
     "subject": "Note how long the checks took",
     "role": "coder"
    }
   ]
  },
  {
   "n": 2,
   "step": 2,
   "title": "Keys that end",
   "what": "A key can get a time in seconds. After that it is gone by itself.",
   "issue": "0002-ends.md",
   "links": [],
   "note": "It chose five defaults by itself and wrote them down.",
   "found": [],
   "missed": [],
   "before": "2835f82",
   "commits": [
    {
     "hash": "00c8458",
     "at": "30 00:28",
     "subject": "Add the second request, and a store made before it",
     "role": "coder"
    },
    {
     "hash": "41f89c5",
     "at": "30 00:29",
     "subject": "Let keys end by themselves with `put K V ttl SECONDS`",
     "role": "coder"
    },
    {
     "hash": "926c174",
     "at": "30 00:29",
     "subject": "Note how long the checks took",
     "role": "coder"
    }
   ]
  },
  {
   "n": 3,
   "step": 2,
   "title": "All or nothing",
   "what": "`batch` makes many changes at once, all of them or none.",
   "issue": "0003-batch.md",
   "links": [],
   "note": "It only made one of its tests faster.",
   "found": [],
   "missed": [],
   "before": "926c174",
   "commits": [
    {
     "hash": "9436cc6",
     "at": "30 00:30",
     "subject": "Add the third request",
     "role": "coder"
    },
    {
     "hash": "b99e629",
     "at": "30 00:32",
     "subject": "Add `batch`, which makes all of its changes or none",
     "role": "coder"
    },
    {
     "hash": "84b98d2",
     "at": "30 00:32",
     "subject": "Note how long the checks took",
     "role": "coder"
    }
   ]
  },
  {
   "n": 4,
   "step": 2,
   "title": "Files that stay small",
   "what": "The program makes its files small by itself.",
   "issue": "0004-tidy.md",
   "links": [],
   "note": null,
   "found": [
    {
     "id": "F1",
     "title": "Writes got slow in a big store",
     "text": "With a million keys one `put` took 0.56 seconds. Before the change it had been 0.12. Now it takes about 0.35.",
     "by": "its own measuring",
     "where": "code",
     "commit": "454ae39"
    }
   ],
   "missed": [
    {
     "id": "W6",
     "title": "Not enough room for a big write",
     "text": "When the store's own data takes a good part of the disk, about a quarter to a half, old data fills the rest. Then no big write and no `compact` works. Small writes still do.",
     "points": 1.5,
     "step": 2
    },
    {
     "id": "W7",
     "title": "Rights for single people get lost",
     "text": "If the file has special rights for one person, that person is locked out after the program has made it small.",
     "points": 1.5,
     "step": 2
    },
    {
     "id": "W8",
     "title": "A small write fills the disk for a moment",
     "text": "On a rather full disk, each small `put` can take all the room for a moment, and writes of other programs fail.",
     "points": 0.5,
     "step": 2
    },
    {
     "id": "W9",
     "title": "The files stay big when a second user writes",
     "text": "Then the program never makes them small.",
     "points": 0.5,
     "step": 2
    },
    {
     "id": "W10",
     "title": "A link is replaced by a file",
     "text": "If the data file is a link to another place, the program puts an ordinary file there without asking.",
     "points": 0.5,
     "step": 2
    },
    {
     "id": "W11",
     "title": "Keys made on purpose slow it down",
     "text": "Somebody can make keys that share one checksum. Then every write rewrites the whole store.",
     "points": 0.5,
     "step": 2
    }
   ],
   "before": "84b98d2",
   "commits": [
    {
     "hash": "76d7442",
     "at": "30 00:34",
     "subject": "Add the fourth request",
     "role": "coder"
    },
    {
     "hash": "454ae39",
     "at": "30 00:41",
     "subject": "Keep the files small without being asked",
     "role": "coder"
    },
    {
     "hash": "aeb0d94",
     "at": "30 00:41",
     "subject": "Note how long the checks took",
     "role": "coder"
    }
   ]
  },
  {
   "n": 5,
   "step": 3,
   "title": "Several computers",
   "what": "Three or more computers, called nodes, hold the same data and go on when one of them breaks.",
   "issue": "0005-nodes.md",
   "links": [],
   "note": null,
   "found": [
    {
     "id": "F2",
     "title": "A node that lost its folder could take itself for new",
     "text": "It could then help to decide without knowing the writes, and confirmed data could be lost. The first 15,000 simulated runs were fine. In a longer run after the work seemed finished, about 1 in 9,000 failed.",
     "by": "its own long simulation",
     "where": "code",
     "commit": "4e17886"
    }
   ],
   "missed": [
    {
     "id": "W12",
     "title": "Two lost folders aren't noticed",
     "text": "Two of three nodes lost their folders at once. The third one goes on answering with old data, and later its own folder holds a mix, without a word.",
     "points": 3,
     "step": 3
    },
    {
     "id": "W13",
     "title": "A long pause when a node comes back",
     "text": "A node missed 300 MB and comes back. If the leading node dies right then, the group gives no answer for 34 seconds. 10 are allowed.",
     "points": 1.5,
     "step": 3
    },
    {
     "id": "W14",
     "title": "Slow disks stop the group",
     "text": "When every disk is slow, the group stops. Here that begins at about 0.7 seconds for each write to the disk.",
     "points": 1.5,
     "step": 3
    },
    {
     "id": "W15",
     "title": "Big values on a slow network",
     "text": "Values of 1 MB hardly get through a network that carries 1 MB in a second.",
     "points": 1.5,
     "step": 3
    },
    {
     "id": "W16",
     "title": "Many open connections",
     "text": "With 500 to 1000 open connections, new clients or well-behaved ones are cut off.",
     "points": 0.5,
     "step": 3
    },
    {
     "id": "W17",
     "title": "A disk that hangs",
     "text": "While the disk of a node hangs, its clients wait and don't even get a `retry`.",
     "points": 0.5,
     "step": 3
    }
   ],
   "before": "aeb0d94",
   "commits": [
    {
     "hash": "8efca03",
     "at": "30 04:17",
     "subject": "Add the fifth request",
     "role": "coder"
    },
    {
     "hash": "810cd06",
     "at": "30 04:27",
     "subject": "Let the nodes of a group agree, and test it with a group in memory",
     "role": "coder"
    },
    {
     "hash": "e8657e2",
     "at": "30 04:36",
     "subject": "Run the store on several computers with `node`",
     "role": "coder"
    },
    {
     "hash": "4e17886",
     "at": "30 04:45",
     "subject": "Let nodes tell each other whom they know, so a lost folder is noticed for sure",
     "role": "coder"
    },
    {
     "hash": "332b4f1",
     "at": "30 04:45",
     "subject": "Note how long the checks took",
     "role": "coder"
    }
   ]
  },
  {
   "n": 6,
   "step": 4,
   "title": "Swap",
   "what": "Change a value only if nobody was faster. Among many who try, one wins.",
   "issue": "0006-swap.md",
   "links": [],
   "note": null,
   "found": [
    {
     "id": "F3",
     "title": "A red check was overlooked",
     "text": "The first version was handed over as finished while one test was red. Two tests had tried to use the same port. The program itself was right.",
     "by": "its own tests",
     "where": "test",
     "commit": "9e60115"
    }
   ],
   "missed": [
    {
     "id": "W18",
     "title": "Many swaps on a slow disk stop the group",
     "text": "50 clients send 1,000 `swap` lines each on a very slow disk. Everybody gets nothing but `retry` for 46 seconds. (Simulated disk.)",
     "points": 1.5,
     "step": 4
    },
    {
     "id": "W19",
     "title": "`put` and `swap` in turn are slow",
     "text": "5,000 such lines on one connection take 3.6 seconds. The other ways need 0.04.",
     "points": 0.5,
     "step": 4
    }
   ],
   "before": "332b4f1",
   "commits": [
    {
     "hash": "2650e56",
     "at": "30 09:09",
     "subject": "Add the sixth request",
     "role": "coder"
    },
    {
     "hash": "ffa18db",
     "at": "30 09:15",
     "subject": "Add `swap`, which only replaces a value that is still the old one",
     "role": "coder"
    },
    {
     "hash": "cc915a6",
     "at": "30 09:15",
     "subject": "Test `swap`, and tell the user about it",
     "role": "coder"
    },
    {
     "hash": "d918277",
     "at": "30 09:15",
     "subject": "Note how long the checks took",
     "role": "coder"
    },
    {
     "hash": "9e60115",
     "at": "30 09:22",
     "subject": "Try all ports of the tests before any program is started",
     "role": "coder"
    },
    {
     "hash": "7fcda02",
     "at": "30 09:22",
     "subject": "Note how long the checks took",
     "role": "coder"
    }
   ]
  },
  {
   "n": 7,
   "step": 4,
   "title": "Keys that end, on nodes too",
   "what": "All nodes agree on when a key has ended, also when their clocks don't.",
   "issue": "0007-ends-on-nodes.md",
   "links": [],
   "note": null,
   "found": [
    {
     "id": "F4",
     "title": "`get` still showed a key that had ended",
     "text": "The entry that ends the key was on its way, and `get` gave the old value for a moment.",
     "by": "its own long simulation",
     "where": "code",
     "commit": "b6a3ef0"
    }
   ],
   "missed": [
    {
     "id": "W20",
     "title": "A clock that was wrong for a second",
     "text": "One clock is an hour ahead for a second and is put right again. After that, keys can end much too late: a key with 10 seconds lasted 19 seconds.",
     "points": 3,
     "step": 4
    }
   ],
   "before": "7fcda02",
   "commits": [
    {
     "hash": "4191dc7",
     "at": "30 09:25",
     "subject": "Add the seventh request",
     "role": "coder"
    },
    {
     "hash": "b6a3ef0",
     "at": "30 09:32",
     "subject": "Let keys end on nodes too, by a time that stands in the log",
     "role": "coder"
    },
    {
     "hash": "40bcfd0",
     "at": "30 09:32",
     "subject": "Test keys that end on nodes, and tell the user about them",
     "role": "coder"
    },
    {
     "hash": "bc21159",
     "at": "30 09:32",
     "subject": "Note how long the checks took",
     "role": "coder"
    },
    {
     "hash": "9b7d405",
     "at": "30 09:37",
     "subject": "Count the time of a key from its `ok` in the test, and shorten the README",
     "role": "coder"
    },
    {
     "hash": "385e917",
     "at": "30 09:37",
     "subject": "Note how long the checks took",
     "role": "coder"
    }
   ]
  },
  {
   "n": 8,
   "step": 5,
   "title": "Repair",
   "what": "Bring back a damaged store up to the first damage, and say what is lost.",
   "issue": "0008-repair.md",
   "links": [],
   "note": "Two of its own tests expected the wrong thing. The program was right.",
   "found": [],
   "missed": [
    {
     "id": "W21",
     "title": "`repair` keeps too little and says `ok`",
     "text": "It said `ok 500` when all 1,202 writes were still whole in the file. The damaged file is kept, so nothing is destroyed.",
     "points": 3,
     "step": 5
    },
    {
     "id": "W22",
     "title": "A disk that can't be read for a moment",
     "text": "One failed read is taken for damage: `repair` says `ok 0` and puts the good store aside. The file is kept. (Simulated.)",
     "points": 3,
     "step": 5
    },
    {
     "id": "W23",
     "title": "`ok` for writes that aren't safe",
     "text": "`repair` says `ok 12` about what a killed `load` had left. A power cut then takes writes 10 to 12 away. (Simulated. It has the same cause as the first mistake of request 1.)",
     "points": 3,
     "step": 5
    },
    {
     "id": "W24",
     "title": "Two damages at once",
     "text": "If the second one lies exactly between two writes, it isn't told. That happened in 19 of 510 tries.",
     "points": 2.5,
     "step": 5
    },
    {
     "id": "W25",
     "title": "A mistyped folder",
     "text": "`repair` on a folder that isn't there says `ok 0`.",
     "points": 1,
     "step": 5
    }
   ],
   "before": "385e917",
   "commits": [
    {
     "hash": "92b502a",
     "at": "30 14:01",
     "subject": "Add the eighth request",
     "role": "coder"
    },
    {
     "hash": "5eab21b",
     "at": "30 14:07",
     "subject": "Add `repair`, which keeps every write before the damage",
     "role": "coder"
    },
    {
     "hash": "2776345",
     "at": "30 14:07",
     "subject": "Test `repair`, and tell the user about it",
     "role": "coder"
    },
    {
     "hash": "7a81cf9",
     "at": "30 14:07",
     "subject": "Note how long the checks took",
     "role": "coder"
    }
   ]
  },
  {
   "n": 9,
   "step": 5,
   "title": "Backup",
   "what": "Make a whole copy of a store in a new folder, or none.",
   "issue": "0009-backup.md",
   "links": [],
   "note": "Its tests killed the copying, filled the disk and ran four copies at once. They found nothing.",
   "found": [],
   "missed": [
    {
     "id": "W26",
     "title": "A backup into the store's own folder",
     "text": "It works, and under a name that the program uses itself, the store can't be used until that folder is moved away. Whoever wrote the request wanted a refusal, but nobody had asked.",
     "points": 1.5,
     "step": 5
    },
    {
     "id": "W27",
     "title": "The wrong group may read the copy",
     "text": "The store can be read by one group only. The copy can be read by another one.",
     "points": 1,
     "step": 5
    },
    {
     "id": "W28",
     "title": "The rest of a killed backup looks like a store",
     "text": "`repair` on it makes a store with 1 of 900 keys.",
     "points": 0.5,
     "step": 5
    }
   ],
   "before": "7a81cf9",
   "commits": [
    {
     "hash": "fd6c0c5",
     "at": "30 14:08",
     "subject": "Add the ninth request",
     "role": "coder"
    },
    {
     "hash": "ba2e9cc",
     "at": "30 14:10",
     "subject": "Add `backup`, which makes a whole copy or none",
     "role": "coder"
    },
    {
     "hash": "f48a1fc",
     "at": "30 14:10",
     "subject": "Test `backup`, and tell the user about it",
     "role": "coder"
    },
    {
     "hash": "a7b5688",
     "at": "30 14:10",
     "subject": "Note how long the checks took",
     "role": "coder"
    }
   ]
  },
  {
   "n": 10,
   "step": 5,
   "title": "Count",
   "what": "Say how many keys there are, all of them or those that start alike.",
   "issue": "0010-count.md",
   "links": [],
   "note": "It took a little more than a minute.",
   "found": [],
   "missed": [],
   "before": "a7b5688",
   "commits": [
    {
     "hash": "0123184",
     "at": "30 14:11",
     "subject": "Add the tenth request",
     "role": "coder"
    },
    {
     "hash": "c6a1831",
     "at": "30 14:12",
     "subject": "Add `count`, for all keys or those that start alike",
     "role": "coder"
    },
    {
     "hash": "6d2a4bc",
     "at": "30 14:12",
     "subject": "Test `count`, and tell the user about it",
     "role": "coder"
    },
    {
     "hash": "0447ac1",
     "at": "30 14:12",
     "subject": "Note how long the checks took",
     "role": "coder"
    }
   ]
  },
  {
   "n": 11,
   "step": 5,
   "title": "A long list in parts",
   "what": "Read a long list piece by piece.",
   "issue": "0011-page.md",
   "links": [],
   "note": "It took less than two minutes.",
   "found": [],
   "missed": [],
   "before": "0447ac1",
   "commits": [
    {
     "hash": "dd48900",
     "at": "30 14:12",
     "subject": "Add the eleventh request",
     "role": "coder"
    },
    {
     "hash": "de3a918",
     "at": "30 14:13",
     "subject": "Let `scan` print only a part: after a key, up to a limit, or both",
     "role": "coder"
    },
    {
     "hash": "f717918",
     "at": "30 14:13",
     "subject": "Test `scan` in parts, and tell the user about it",
     "role": "coder"
    },
    {
     "hash": "1a01569",
     "at": "30 14:13",
     "subject": "Note how long the checks took",
     "role": "coder"
    }
   ]
  }
 ],
 "four": {
  "ways": [
   "Plain",
   "Light",
   "Light with lasting tests",
   "Full method"
  ],
  "steps": [
   {
    "title": "The store",
    "what": "put, get, delete, scan, load and compact on one computer",
    "dollars": [
     3.34,
     7.1,
     11.3,
     17.25
    ],
    "ai_minutes": [
     6.5,
     12.9,
     20.0,
     37.8
    ],
    "check_minutes": [
     0.9,
     4.6,
     24.0,
     52.7
    ],
    "whole_minutes": [
     7.4,
     16.8,
     43.5,
     58.3
    ],
    "causes": [
     5,
     6,
     3,
     6
    ],
    "weighted": [
     10,
     10.5,
     7,
     11
    ],
    "clean": [
     3.88,
     3.83,
     4.12,
     3.38
    ],
    "product": [
     719,
     1034,
     1165,
     931
    ],
    "tests": [
     625,
     386,
     1771,
     1603
    ],
    "complexity": [
     24,
     28,
     25,
     10
    ]
   },
   {
    "title": "Three changes",
    "what": "keys that end by themselves, many writes at once or none, and files that stay small",
    "dollars": [
     5.55,
     11.83,
     14.05,
     31.41
    ],
    "ai_minutes": [
     9.8,
     20.4,
     22.5,
     52.5
    ],
    "check_minutes": [
     5.7,
     19.7,
     45.6,
     85.0
    ],
    "whole_minutes": [
     14.9,
     40.2,
     67.7,
     110.0
    ],
    "causes": [
     6,
     3,
     5,
     5
    ],
    "weighted": [
     5,
     5,
     4.5,
     5
    ],
    "clean": [
     3.96,
     3.33,
     4.0,
     3.38
    ],
    "product": [
     974,
     1542,
     1441,
     1172
    ],
    "tests": [
     1121,
     699,
     2625,
     4693
    ],
    "complexity": [
     30,
     29,
     28,
     10
    ]
   },
   {
    "title": "Several computers",
    "what": "three or more nodes with the same data, which go on when one breaks",
    "dollars": [
     8.53,
     14.48,
     43.68,
     47.0
    ],
    "ai_minutes": [
     20.3,
     31.0,
     73.8,
     87.3
    ],
    "check_minutes": [
     14.8,
     28.5,
     194.5,
     198.2
    ],
    "whole_minutes": [
     35,
     58,
     258,
     233
    ],
    "causes": [
     6,
     5,
     3,
     7
    ],
    "weighted": [
     8.5,
     5.5,
     4.5,
     10
    ],
    "clean": [
     4.08,
     3.88,
     3.54,
     3.71
    ],
    "product": [
     3013,
     4568,
     4842,
     2999
    ],
    "tests": [
     2588,
     1250,
     5765,
     11060
    ],
    "complexity": [
     41,
     56,
     73,
     10
    ]
   },
   {
    "title": "Two changes",
    "what": "change a value only if nobody was faster, and keys that end on all nodes",
    "dollars": [
     7.96,
     13.99,
     17.81,
     41.18
    ],
    "ai_minutes": [
     14.4,
     21.3,
     25.5,
     58.2
    ],
    "check_minutes": [
     17.0,
     23.5,
     63.9,
     267
    ],
    "whole_minutes": [
     31,
     44,
     91,
     268
    ],
    "causes": [
     3,
     1,
     1,
     2
    ],
    "weighted": [
     5,
     3,
     1.5,
     2
    ],
    "clean": [
     4.21,
     3.42,
     3.46,
     3.75
    ],
    "product": [
     3463,
     5180,
     5218,
     3222
    ],
    "tests": [
     3267,
     1554,
     6785,
     14467
    ],
    "complexity": [
     47,
     65,
     73,
     10
    ]
   },
   {
    "title": "Four changes",
    "what": "repair a damaged store, make a copy, count, and read a long list in parts",
    "dollars": [
     6.07,
     15.45,
     16.47,
     46.54
    ],
    "ai_minutes": [
     10.6,
     25.8,
     24.3,
     74.5
    ],
    "check_minutes": [
     7.0,
     20.9,
     47.7,
     333.7
    ],
    "whole_minutes": [
     17.8,
     46.6,
     72.6,
     363.4
    ],
    "causes": [
     8,
     5,
     2,
     5
    ],
    "weighted": [
     15.5,
     7.5,
     2,
     7.5
    ],
    "clean": [
     4.125,
     3.625,
     3.625,
     3.417
    ],
    "product": [
     3875,
     6207,
     5861,
     3849
    ],
    "tests": [
     4049,
     1925,
     8310,
     20698
    ],
    "complexity": [
     59,
     65,
     73,
     10
    ]
   }
  ]
 },
 "others": [
  {
   "repo": "https://github.com/radumarias/minikv-plain",
   "page": "https://claude.ai/artifact/Hb2oZk1xbA2sgMMWGqRCwu"
  },
  {
   "repo": "https://github.com/radumarias/minikv-light",
   "page": "https://claude.ai/artifact/HaLpDxbo2Qz31rdLZ8ecGC"
  },
  {
   "repo": "https://github.com/radumarias/minikv-light-lasting-tests",
   "page": "https://claude.ai/artifact/QqQRTjbVGVTABUb6Y1iT5Q"
  },
  {
   "repo": "https://github.com/radumarias/minikv-full",
   "page": "https://claude.ai/artifact/9bV9phY1TaCnZrGiyK7ts3"
  }
 ],
 "diagram": {
  "nodes": {
   "ask": [
    "person",
    "The user",
    "writes a request"
   ],
   "build": [
    "coder",
    "Coding agent",
    "builds it"
   ],
   "test": [
    "coder",
    "Coding agent",
    "writes its tests"
   ],
   "checks": [
    "auto",
    "Automatic",
    "the checks run"
   ],
   "longer": [
    "coder",
    "Coding agent",
    "tries it for longer"
   ],
   "done": [
    "auto",
    "Finished",
    "nobody else looks"
   ]
  },
  "edges": "ask --> build\nbuild --> test\ntest --> checks\nchecks -.->|red| build\nchecks -->|green| longer\nlonger -.->|a mistake| build\nlonger --> done",
  "steps": [
   {
    "at": "ask",
    "text": "The user asks for the same store on several computers. An AI played the user."
   },
   {
    "at": "build",
    "via": [
     "ask>build"
    ],
    "text": "The coding agent starts at once. It asks nothing, and it writes down what it chose where the request leaves something open."
   },
   {
    "at": "test",
    "via": [
     "build>test"
    ],
    "text": "It writes its own tests. Here it even made a simulated group of nodes that lose their power, their messages and their folders."
   },
   {
    "at": "checks",
    "via": [
     "test>checks"
    ],
    "green": [
     "checks"
    ],
    "text": "All checks are green, after 15,000 simulated runs."
   },
   {
    "at": "longer",
    "via": [
     "checks>longer"
    ],
    "red": [
     "longer"
    ],
    "text": "It lets the simulation run longer, and one run in about 9,000 loses confirmed data. A node with a lost folder had taken itself for new."
   },
   {
    "at": "build",
    "via": [
     "longer>build"
    ],
    "text": "It fixes the mistake: nodes now tell each other whom they know."
   },
   {
    "at": "done",
    "via": [
     "longer>done"
    ],
    "text": "That's all. Nobody reads the code. So it stays unnoticed that nobody asked what should happen when two folders are lost at once."
   }
  ]
 }
};
