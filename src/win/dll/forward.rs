use super::*;

pub(super) const MAX_FORWARDS: usize = 64;

pub(super) fn split_forward(target: &str) -> Option<(String, String)> {
    let (dll, symbol) = target.rsplit_once('.')?;
    let dll = dll.trim_end_matches(' ');
    if dll.is_empty()
        || dll.ends_with('.')
        || dll.contains(['/', '\\', ':', '!'])
        || dll.bytes().any(|b| b.is_ascii_control())
        || symbol.is_empty()
    {
        return None;
    }
    let mut dll = dll.to_ascii_lowercase();
    if !dll.contains('.') {
        dll.push_str(".dll");
    }
    if api_set::is_contract(&dll) {
        dll = api_set::target(&dll)?.to_owned();
    }
    let symbol = if let Some(number) = symbol.strip_prefix('#') {
        if !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        format!("#{}", number.parse::<u16>().ok()?)
    } else {
        symbol.to_owned()
    };
    Some((dll, symbol))
}

pub(super) fn bind_slot(
    mem: &mut crate::pe::arena::Arena,
    iat: &[usize],
    redirects: &mut super::Redirects,
    index: usize,
    target: u64,
) -> Result<()> {
    let slot = *iat.get(index).ok_or("missing DLL import slot")?;
    // Guest code may already have copied the unresolved IAT pointer to a register.
    redirects.bind(iat.len(), index, target);
    let word = crate::wow::word() as usize;
    let target = crate::wow::gate(target);
    mem[slot..slot + word].copy_from_slice(&target.to_le_bytes()[..word]);
    Ok(())
}

impl Libraries {
    pub(crate) fn retain_forward(
        &mut self,
        owner: u64,
        dependencies: Vec<usize>,
        first_new: usize,
    ) {
        let source = self
            .entries
            .iter()
            .position(|lib| lib.alive && lib.module.base == owner);
        for index in dependencies {
            let Some(source) = source else {
                self.entries[index].refs = usize::MAX;
                continue;
            };
            if source == index || self.entries[source].dependencies.contains(&index) {
                continue;
            }
            self.entries[source].dependencies.push(index);
            if index < first_new {
                let lib = &mut self.entries[index];
                lib.refs = lib.refs.saturating_add(1);
            }
        }
    }

    pub(crate) fn release_dependencies(&mut self, owner: usize, detach: &mut Vec<usize>) {
        for index in std::mem::take(&mut self.entries[owner].dependencies)
            .into_iter()
            .rev()
        {
            if self.entries[index].release() {
                detach.push(index);
            }
        }
    }
}

impl System {
    pub(in crate::win) fn pe_proc_address(
        &mut self,
        image: &mut Image,
        owner: u64,
        export: Option<Export>,
        trace: bool,
    ) -> Result<u64> {
        if let Some(Export::Address(address)) = export {
            return Ok(address);
        }
        let mut loads = Vec::new();
        let Some((address, dependencies)) =
            self.follow_export(image, export, Some(&mut loads), false)?
        else {
            set_error(image, 127)?;
            return Ok(0);
        };
        if loads.is_empty() {
            self.libraries
                .retain_forward(owner, dependencies, self.libraries.entries.len());
        } else {
            self.install_libraries(
                image,
                loads,
                trace,
                AfterAttach::Lookup {
                    owner,
                    dependencies,
                },
            )?;
        }
        Ok(address)
    }

    pub(super) fn follow_export(
        &mut self,
        image: &mut Image,
        mut export: Option<Export>,
        mut loads: Option<&mut Vec<Load>>,
        variables: bool,
    ) -> Result<Option<(u64, Vec<usize>)>> {
        let mut visited = Vec::new();
        let mut dependencies = Vec::new();
        loop {
            let target = match export {
                Some(Export::Address(address)) => return Ok(Some((address, dependencies))),
                Some(Export::Forward(target)) => target,
                None => return Ok(None),
            };
            let Some(pair) = split_forward(&target) else {
                return Ok(None);
            };
            if visited.len() >= MAX_FORWARDS || visited.contains(&pair) {
                return Ok(None);
            }
            let (dll, symbol) = &pair;
            if let Some((index, lib)) = self.libraries.by_name(dll) {
                if loads.is_none() && !variables && !lib.initialized {
                    return Ok(None);
                }
                dependencies.push(index);
                export = lib.module.export(image, symbol)?;
            } else if variables {
                return Ok(None);
            } else if let Some(staged) = loads.as_deref_mut()
                && let Some(index) = self.forward_library(image, staged, dll)?
            {
                dependencies.push(self.libraries.entries.len() + index);
                export = staged[index].image.export_target(symbol)?;
            } else if let Some(handle) = self.module_by_name(image, dll) {
                if handle == image.base {
                    export = image.export_target(symbol)?;
                } else {
                    if self.modules.get("steam_api64.dll") == Some(&handle) && !steam_export(symbol)
                    {
                        return Ok(None);
                    }
                    let address = self.public_proc(image, handle, pair.1)?;
                    return Ok((address != 0).then_some((address, dependencies)));
                }
            } else {
                return Ok(None);
            }
            visited.push(pair);
        }
    }

    pub(super) fn forward_library(
        &mut self,
        image: &Image,
        staged: &mut Vec<Load>,
        dll: &str,
    ) -> Result<Option<usize>> {
        let Some((name, path)) = local_name(dll) else {
            return Ok(None);
        };
        if let Some(index) = staged.iter().position(|l| l.name == name) {
            return Ok(Some(index));
        }
        if self.prepare_library(image, staged, name, path)? {
            return Ok(Some(staged.len() - 1));
        }
        Ok(None)
    }

    /// Points the imports from `first` on that this library answers at it, or only those that nobody calls.
    pub(super) fn bind_library(
        &mut self,
        image: &mut Image,
        owner: usize,
        first: usize,
        variables: bool,
    ) -> Result<()> {
        let lib = &self.libraries.entries[owner];
        if self.libraries.vulkan_imports_builtin && lib.name == VULKAN {
            return Ok(());
        }
        let mut linked = false;
        for (index, import) in image.imports.values().enumerate().skip(first) {
            let Some((dll, symbol)) = import.split_once('!') else {
                continue;
            };
            if lib.name != dll || image.iat[index] == usize::MAX {
                continue;
            }
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            if scaler::watches(dll, symbol) {
                continue;
            }
            match lib.module.export(image, symbol)? {
                Some(Export::Address(target))
                    if variables && image.exec.iter().any(|r| r.contains(&target)) => {}
                Some(Export::Address(target)) => {
                    bind_slot(
                        &mut image.mem,
                        &image.iat,
                        &mut self.libraries.redirects,
                        index,
                        target,
                    )?;
                    linked = true;
                }
                Some(Export::Forward(_)) => self.libraries.deferred.push((owner, index)),
                None => (),
            }
        }
        if linked {
            self.libraries.entries[owner].refs = usize::MAX;
        }
        Ok(())
    }

    /// Back to the gates, for a library that did not start.
    pub(super) fn unbind_library(&mut self, image: &mut Image, owner: usize) -> Result<()> {
        let module = &self.libraries.entries[owner].module;
        for index in 0..self.libraries.redirects.len() {
            if module.contains(self.libraries.redirects[index]) {
                let gate = crate::pe::IMPORTS + index as u64 * 16;
                let redirects = &mut self.libraries.redirects;
                if image.iat[index] != usize::MAX {
                    bind_slot(&mut image.mem, &image.iat, redirects, index, gate)?;
                }
                redirects.bind(image.iat.len(), index, 0);
            }
        }
        Ok(())
    }

    pub(super) fn bind_deferred(&mut self, image: &mut Image) -> Result<()> {
        if self.libraries.deferred.is_empty() {
            return Ok(());
        }
        for (owner, index) in std::mem::take(&mut self.libraries.deferred) {
            let lib = &self.libraries.entries[owner];
            if !lib.alive {
                continue;
            }
            let ip = crate::pe::IMPORTS + index as u64 * 16;
            let (_, symbol) = image
                .imports
                .get(&ip)
                .and_then(|s| s.split_once('!'))
                .ok_or("missing deferred DLL import")?;
            let export = lib.module.export(image, symbol)?;
            // Before attach only data may cross a cycle. Activation revisits the functions.
            let variables = !lib.initialized;
            let Some((target, dependencies)) =
                self.follow_export(image, export, None, variables)?
            else {
                if !variables {
                    self.libraries.deferred.push((owner, index));
                }
                continue;
            };
            if variables && image.exec.iter().any(|r| r.contains(&target)) {
                continue;
            }
            bind_slot(
                &mut image.mem,
                &image.iat,
                &mut self.libraries.redirects,
                index,
                target,
            )?;
            self.libraries.entries[owner].refs = usize::MAX;
            for index in dependencies {
                self.libraries.entries[index].refs = usize::MAX;
            }
        }
        Ok(())
    }
}
