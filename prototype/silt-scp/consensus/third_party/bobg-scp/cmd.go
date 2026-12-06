package scp

import (
	"context"
	"sync"
)

// Commands for the Node goroutine.

type Cmd interface{}

type msgCmd struct {
	msg *Msg
}

type deferredUpdateCmd struct {
	slot *Slot
}

type newRoundCmd struct {
	slot *Slot
}

type rehandleCmd struct {
	slot *Slot
}

type delayCmd struct {
	ms int
}

// Internal channel for queueing and processing commands.

type cmdChan struct {
	cond sync.Cond
	cmds []Cmd
}

func newCmdChan() *cmdChan {
	result := new(cmdChan)
	result.cond.L = new(sync.Mutex)
	return result
}

func (c *cmdChan) write(cmd Cmd) {
	c.cond.L.Lock()
	c.cmds = append(c.cmds, cmd)
	c.cond.Broadcast()
	c.cond.L.Unlock()
}

func (c *cmdChan) read(ctx context.Context) (Cmd, bool) {
	c.cond.L.Lock()
	defer c.cond.L.Unlock()

	// Keep Wait and Unlock on the same waiter. A canceled peer must be able
	// to leave an idle slot without a parked goroutine owning its mutex.
	stop := context.AfterFunc(ctx, func() {
		c.cond.L.Lock()
		c.cond.Broadcast()
		c.cond.L.Unlock()
	})
	defer stop()
	for len(c.cmds) == 0 && ctx.Err() == nil {
		c.cond.Wait()
	}
	if ctx.Err() != nil {
		return nil, false
	}
	result := c.cmds[0]
	c.cmds = c.cmds[1:]
	return result, true
}
