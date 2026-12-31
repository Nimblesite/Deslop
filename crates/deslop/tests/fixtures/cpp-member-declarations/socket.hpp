#pragma once

namespace network {

class Socket {
public:
	Socket();
	Socket(const Socket& other) = default;
	Socket& operator=(const Socket& other) = delete;
	virtual ~Socket() = default;
	virtual long send_bytes() const = 0;
	virtual long receive_bytes() const = 0;
	long resize(long capacity);
	bool connect(long address, long port) const;
	void close(long linger);
	void configure(long timeout, long retries);
};

}  // namespace network
