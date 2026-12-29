//! What a queue got after it began to wait for a signal that nobody has ordered yet.
//! The device has a single queue for all, so nothing in it can wait for what follows.
//! The orders stay here until another queue or the processor signals the fence, and
//! meanwhile every submission takes the general path, one at a time.
use super::*;
use queue::Item;
use std::collections::VecDeque;
use std::sync::LazyLock;

enum Order {
    Run(Vec<Item>),
    Signal(u64, u64, u64),
    Wait(u64, u64, u64),
}

struct Held {
    queue: u64,
    // The signal that it waits for.
    fence: u64,
    value: u64,
    wait_call: Option<u64>,
    orders: VecDeque<Order>,
    // How its orders will leave the back buffer.
    back: queue::Back,
}

#[derive(Default)]
pub(super) struct Orders(Vec<Held>);

fn enabled() -> bool {
    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("BLACK_FUTURE12").is_none_or(|v| v != "0"));
    *ENABLED
}

impl Orders {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn of(&mut self, queue: u64) -> Option<&mut Held> {
        self.0.iter_mut().find(|held| held.queue == queue)
    }

    /// Whether a queue still has to draw or show what is in the chain.
    pub(super) fn frames(&self) -> bool {
        let mut orders = self.0.iter().flat_map(|held| &held.orders);
        orders.any(|order| matches!(order, Order::Run(items) if items.iter().any(Item::frames)))
    }
}

impl Graphics {
    /// Whether what is ordered now runs after this value of a fence. Nobody can
    /// signal one that is gone.
    fn follows(&self, fence: u64, value: u64) -> bool {
        self.fences.get(&fence).is_none_or(|f| {
            f.progress.completed() >= value || f.queued.is_some_and(|queued| queued >= value)
        })
    }

    /// Forgets the waits that a signal has met, wherever they are. It counts though
    /// the processor takes the fence back later, or another one takes its address.
    pub(super) fn meet_waits(&mut self) {
        let mut waiting = std::mem::take(&mut self.held);
        for held in &mut waiting.0 {
            held.orders.retain(|order| {
                if let Order::Wait(f, v, call) = *order
                    && self.follows(f, v)
                {
                    delivery::event(Mark::Satisfied, call, f, v);
                    return false;
                }
                true
            });
        }
        self.held = waiting;
    }

    /// Holds what a queue gets from now on. Returns false if this device cannot.
    pub(super) fn hold(&mut self, queue: u64, fence: u64, value: u64) -> bool {
        if !enabled() || !self.local_lists() {
            return false;
        }
        self.queue.future_waits += 1;
        let count = self.queue.future_waits;
        if count == 1 || count >= 1024 && count.is_power_of_two() {
            eprintln!("compat D3D12 future waits count={count}");
        }
        crate::timeline::note("hold", fence, value);
        delivery::event(Mark::Hold, queue, fence, value);
        let back = self.back();
        self.held.0.push(Held {
            queue,
            fence,
            value,
            wait_call: Some(delivery::current_call()),
            orders: VecDeque::new(),
            back,
        });
        true
    }

    /// Forgets a queue that is gone, whose address another one can take. Its lists
    /// never run, so they leave their allocators.
    pub(super) fn forget_queue(&mut self, queue: u64) {
        let gone = self.held.0.extract_if(.., |held| held.queue == queue);
        for order in gone.flat_map(|held| held.orders) {
            let Order::Run(items) = order else { continue };
            for item in items {
                if let Item::Execute(from) = item {
                    self.submission.start(from.allocator);
                }
            }
        }
    }

    /// A blank frame must wait for the same signal as a drawn one.
    pub(super) fn hold_present(&mut self, interval: u32, flags: u32) -> bool {
        let Some(held) = self.held.of(self.swap.queue()) else {
            return false;
        };
        held.back.advance();
        let item = Item::Present {
            interval,
            flags,
            origin: delivery::item(Work::Present, interval.into(), flags.into()),
        };
        held.orders.push_back(Order::Run(vec![item]));
        self.swap.advance();
        true
    }
}

impl System {
    /// Answers a submission while some queue waits, or leaves it to the usual path.
    pub(super) fn hold12(&mut self, method: &str, cpu: &Cpu, image: &Image) -> Result<Option<u64>> {
        let [this, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let g = &mut self.gpu12;
        let execute = method == "ExecuteCommandLists" && (1..=4096).contains(&(b as u32));
        if execute && g.is(Queue, this) {
            let back = g.held.of(this).map(|held| held.back);
            let captured = g.capture(image, this, [u64::from(b as u32), c], back)?;
            let Some((items, back)) = captured else {
                return match g.held.of(this) {
                    Some(_) => Err("D3D12 list cannot wait for a future signal".into()),
                    None => Ok(None),
                };
            };
            if let Some(held) = g.held.of(this) {
                held.back = back;
                held.orders.push_back(Order::Run(items));
            } else {
                g.queue.restore(items);
                self.run_queue12(image)?;
            }
            return Ok(Some(0));
        }
        let order = match method {
            "QueueSignal" if g.fences.contains_key(&b) => {
                Order::Signal(b, c, delivery::current_call())
            }
            "QueueWait" if g.fences.contains_key(&b) => Order::Wait(b, c, delivery::current_call()),
            _ => return Ok(None),
        };
        let over = matches!(order, Order::Wait(fence, value, _) if g.follows(fence, value));
        let Some(held) = g.held.of(this) else {
            return Ok(None);
        };
        if !over {
            delivery::event(
                if method == "QueueWait" {
                    Mark::HeldWait
                } else {
                    Mark::HeldSignal
                },
                this,
                b,
                c,
            );
            held.orders.push_back(order);
        }
        Ok(Some(0))
    }

    /// Orders what waited for signals that came, which can bring others.
    pub(super) fn release12(&mut self, image: &mut Image) -> Result<()> {
        loop {
            let g = &mut self.gpu12;
            let ready = |held: &Held| g.follows(held.fence, held.value);
            let Some(at) = g.held.0.iter().position(ready) else {
                return Ok(());
            };
            let held = &mut g.held.0[at];
            crate::timeline::note("unhold", held.fence, held.value);
            if let Some(wait) = held.wait_call.take() {
                delivery::event(Mark::ReleaseCall, wait, held.queue, 0);
                delivery::event(Mark::Release, held.queue, held.fence, held.value);
            }
            match held.orders.pop_front() {
                None => drop(g.held.0.remove(at)),
                Some(Order::Wait(fence, value, call)) => {
                    held.wait_call = Some(call);
                    (held.fence, held.value) = (fence, value);
                }
                Some(Order::Signal(fence, value, call)) => {
                    delivery::event(Mark::ResumeSignal, call, fence, value);
                    let _origin = delivery::resume(call);
                    self.signal12(fence, value, image)?;
                }
                Some(Order::Run(items)) => {
                    g.queue.restore(items);
                    self.run_queue12(image)?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
